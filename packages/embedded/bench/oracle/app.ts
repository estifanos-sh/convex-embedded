/**
 * The application the replay oracle ({@link Replay}) runs: one replicated table, `notes`, keyed by
 * a plain `key`, with a plain number and a held field of each kind (text, rich text, list, tree,
 * a map of plain keys, an object nesting a text), and the replicated functions a device's records
 * replay: an insert (refused after it wrote, when asked), an insert that writes a held field of
 * its row again, an edit of one field (reading the `count` query before or after its write when
 * asked, and writing more than its argument when asked), an edit through a nested replicated
 * call that reads and writes the caller's row, an edit through a nested replicated call that reads
 * the row's text its call's earlier records wrote and stamps it in a plain column, an edit of a plain
 * column after a nested query on the stale snapshot, a delete, and an append to the row's list as
 * it reads it (the `behind` check's `kinds:grow`), and `large`: rows' texts read, the first
 * `writes` of them written, then the first by a nested call (`bench/linear/convex/nests.ts`,
 * `large`), and `type`: text typed into the row's text at a position, as it reads it (the
 * `unread` check's `notes:edit`), and `note`: an optional held text inserted with the row or set
 * and removed by a patch (the `removed` shape), and `block` and `split`: a `blocks` row inserted, by
 * `split` with its id placed after a block's in another block's held `order`, or at its end, as an
 * editor's Enter does (the `split` shape), and `join`: a block's id taken out of another block's
 * held `order`, as an editor's Backspace does (the `joined` shape), and `link` and `relink`: a
 * block's held `cells`, a list of objects each naming a block by id, its first cell pointed at a
 * block `link` inserts, the cell kept or written anew, or at one `relink` names, `relink`
 * appending a cell (the `relinked` shape), and `skim`: the row's text written or not, then reads
 * until its transaction has no index range left (the `unwritten` shape), and `put`: one field of a
 * row patched by its id unread, a write that defers its fold (the `wedge` shape), and `parent`,
 * `rank` and `child`: a `parents` row, which holds no collaborative field, inserted and its number
 * set, and a `notes` row inserted copying the number of the parent its argument names by id, refused
 * where that parent is not found, as an application refuses a parent its lookup cannot find (the
 * `child` shape), and `mirror`: text typed into the row's text at a position, as it reads it, and
 * the rich text written as the text it leaves, as an editor keeps a search copy beside its content
 * (`demos/notes/convex/lib/blocks.ts`, `copied`; the `torn` shape), and `twin`: a row's rich texts, its
 * rich text and the optional `gloss` and {@link GLOSSES}, patched by its id unread, each the value
 * its argument names, fields the field log holds, a write that defers its fold (the `cut` shape and
 * the `seeks` probe), and `jot`: the row's held texts, `body`, {@link NOTE} and {@link TEXTS},
 * patched by its id unread, a write that defers its fold (the `seeks` probe's held fields), and
 * `span`: a `parents` row inserted and two rows' rich texts patched by their ids unread, an effect
 * beyond one row's collaborative fields (the `beyond` shape), and `twain`: a row's rich text patched
 * by its id with its argument, and its plain number set to which of its rich text and `gloss` held
 * `seen` as the run read them (the `reads` shape), and `press`: text typed into a row's rich
 * text at a position, as the run reads it, as `bench/linear/convex/notes.ts`'s `edit` does (the
 * `away` shape), and `beside`: the same typing, `gloss` written back as the run reads it (the
 * `beside` shape), and `trim`: a row's {@link REFS} read, the text its argument names cut from
 * each item's text and an item put first, as the run reads it (the `trailed` shape), and `pin`: a row's {@link REFS} or {@link OUTLINE}
 * patched by its id with its argument, and a `parents` row inserted holding the `_id`, `ref` and
 * `parent` of the argument's item whose text is `pick`, as an application keeps an item's id in
 * another table, and `lay`: one of them or {@link TASKS} patched by its id unread (the `pins`
 * and `outlined` shapes), and `tag`: a
 * `parents` row inserted and a row's held `body` patched by its id unread, an effect beyond one
 * row with a held field (the `whole` shape), and `label`: a row's plain `label` patched by its id
 * unread, a write of no collaborative field (the `labeled` shape), and `relabel`: the same write
 * made by a nested call of `label` (the `relabeled` shape), and `forge`: a `ConvexError` whose data
 * names Embedded's limit refusal or a control signal, {@link FORGED}, which the deployment keeps as the application's,
 * and `forgeNested`: the same thrown by a nested call of `forge`, and `opened`: a row inserted
 * holding a `ctx.open` result over sealed input, which only a device's sealed after-image fills
 * (docs/spec/fields/sealed.yaml, Opened), and `listed`: a page of
 * `notes` whose handler throws a `ConvexError` naming `EMBEDDED_COMMIT_INDETERMINATE` when asked
 * (docs/spec/errors/codes.yaml, Forged; the `forged` shape), and `save` and `restore`: a savepoint
 * of a row, and a restore of one (the `restore` shape), and `keep`: a row's rich text and
 * {@link REFS} read and cut to their last characters and first items (the `rewrite` shape), and
 * `heavy`: `parents` rows written until the transaction's `bytesWritten` leaves `room`, answering
 * `value` characters (docs/spec/storage/outbox.md, Twice; the `kept` shape), and `spend`: a row
 * read, index ranges spent until `room` are left, then the row deleted, or its `body` patched where
 * `body` is given (docs/spec/runtime/limits/transactions.yaml, Guarded; the `spent` shape). Each
 * is registered in a {@link Registry} as Convex registers the application's
 * modules: its functions, their transports, the module's run, the settle module and the push
 * endpoint.
 */
import {
  createFunctionHandle,
  componentsGeneric,
  type FunctionReference,
  makeFunctionReference,
  mutationGeneric,
  paginationOptsValidator,
  queryGeneric,
} from "convex/server";
import {
  ConvexError,
  type GenericId,
  type GenericValidator,
  type Infer,
  type Value,
  v,
} from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import type { HeldField } from "../../src/lib/write";
import { Paged } from "../../src/server/paged";

import { encodeAnalysis } from "../../src/schema/analysis";
import { stampManifest } from "../../src/schema/stamp";
import { Loads } from "../../src/component/loads";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { e } from "../../src/values";
import { type EmbeddedComponent, defineEmbedded } from "../../src/server/define";
import { Module } from "../../src/server/module";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import { Keyrings } from "../../src/keyrings/keyrings";
import { Pull } from "../../src/server/pull";
import { Settle } from "../../src/server/settle";
import { Transport } from "../../src/server/transport";
import { Transports } from "../../src/server/transports";
import { Writers } from "../../src/server/writers";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { LIMITS } from "../../src/lib/limits";
import { record } from "../../src/lib/record";
import type { Kind } from "../../src/sequence/schema";
import type { Kind as Drawn } from "./model";
import { Registry } from "./registry";
import { Tokens } from "./values";
import { WALKED } from "./walked";

/** What a `heavy` row costs beside its `pin`: its writes leave their room within it. */
const PADDED = 256;
/** The bytes of one row a `deferring` reads to spend its transaction's. */
export const PADDING = 100_000;

/** What `forge` throws, by its `signal`: Embedded's limit refusal, then each control signal
 * Embedded's own functions throw to one another, named by the application
 * (docs/spec/errors/codes.yaml, Forged). */
export const FORGED: readonly Record<string, Value>[] = [
  { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
  { embeddedRekey: true },
  { embeddedUnread: true },
  { embeddedUnnamed: true },
  { embeddedUnpushed: { kind: "forwarded", value: "paid" } },
  { embeddedUnpushed: { kind: "reclaimed" } },
  { embeddedToken: "0".repeat(32), chunk: { value: "paid" } },
  { embeddedToken: "0".repeat(32), chunk: "reclaimed" },
  { embeddedToken: "0".repeat(32), chunk: "embeddedRekey" },
  { embeddedUnfiled: { kind: "prepared", step: null } },
  {
    embeddedUnfiled: {
      kind: "thrown",
      thrown: {
        error: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" },
        audiences: [],
        argued: [],
        files: [],
      },
      wrote: false,
    },
  },
  { embeddedUnfiled: { kind: "short", stood: 0 } },
  { embeddedUnfiled: { kind: "alone" } },
  { embeddedUnfiled: { kind: "judged", judgment: { kind: "again" } } },
  { embeddedUnfiled: { kind: "judged", judgment: { kind: "stale" } } },
];

/** The held fields, by the kind the generator draws their values as. */
export const HELD = {
  body: "text",
  rich: "rich",
  items: "list",
  nodes: "tree",
  props: "map",
  meta: "object",
} as const;
export type Held = keyof typeof HELD;
/** The optional held text no draw writes, which {@link App}'s `note` sets and removes (the
 * `removed` shape). */
export const NOTE = "note";
/** The optional rich texts besides `gloss` that `twin` writes and no draw does (the `seeks`
 * probe). */
export const GLOSSES = [
  "g1",
  "g2",
  "g3",
  "g4",
  "g5",
  "g6",
  "g7",
  "g8",
  "g9",
  "g10",
  "g11",
  "g12",
  "g13",
  "g14",
] as const;
/** The optional held texts besides `note` that `jot` writes and no draw does (the `seeks`
 * probe's held fields). */
export const TEXTS = ["t1", "t2", "t3", "t4", "t5", "t6"] as const;
/** A list of objects nesting a text and a list, which the field log holds, no draw writes, and
 * only the `planted` shape inserts. */
export const BLOCKS = "blocks";
/** A list and a tree the field log holds, of items nesting a text and a list and naming a `blocks`
 * row, which no draw writes and only the `pins` shape does. */
export const REFS = "refs";
export const OUTLINE = "outline";
/** A map whose text the log pages, its list one no chunk holds (docs/spec/fields/merge.yaml, Holds). */
export const FOLIO = "folio";
/** A held tree of items nesting a text, which no draw writes and only the `outlined` shape does
 * (docs/spec/fields/kinds.yaml, Composed). */
export const TASKS = "tasks";
/** A list of int64 grids, whose codec passes Convex's measure of it, which no draw writes and only
 * the `raw` shape does. */
export const GRID = "grid";
/** A field a device views: a drawn held field, or {@link NOTE}. */
export type Viewable =
  | Held
  | typeof NOTE
  | (typeof TEXTS)[number]
  | typeof GRID
  | typeof TASKS
  | "gloss"
  | (typeof GLOSSES)[number];
export type Column = Held | "n";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({
    key: v.string(),
    n: v.number(),
    detail: v.optional(v.object({ n: v.number() })),
    body: e.text(),
    rich: e.rich(),
    items: e.list(v.object({ k: v.string() })),
    nodes: e.tree(v.object({ k: v.string() })),
    props: e.object(v.object({ a: v.optional(v.string()), b: v.optional(v.string()) })),
    meta: e.object(v.object({ title: v.optional(e.text()), m: v.optional(v.string()) })),
    note: v.optional(e.text()),
    gloss: v.optional(e.rich()),
    g1: v.optional(e.rich()),
    g2: v.optional(e.rich()),
    g3: v.optional(e.rich()),
    g4: v.optional(e.rich()),
    g5: v.optional(e.rich()),
    g6: v.optional(e.rich()),
    g7: v.optional(e.rich()),
    g8: v.optional(e.rich()),
    g9: v.optional(e.rich()),
    g10: v.optional(e.rich()),
    g11: v.optional(e.rich()),
    g12: v.optional(e.rich()),
    g13: v.optional(e.rich()),
    g14: v.optional(e.rich()),
    t1: v.optional(e.text()),
    t2: v.optional(e.text()),
    t3: v.optional(e.text()),
    t4: v.optional(e.text()),
    t5: v.optional(e.text()),
    t6: v.optional(e.text()),
    blocks: v.optional(e.list(v.object({ t: e.text(), tags: v.optional(e.list(v.string())) }))),
    refs: v.optional(
      e.list(
        v.object({
          t: e.text(),
          ref: v.optional(v.id("blocks")),
          tags: v.optional(e.list(v.string())),
        }),
      ),
    ),
    folio: v.optional(
      e.object(
        v.object({
          text: v.optional(e.text()),
          parts: v.optional(
            e.list(v.object({ t: e.text(), tags: v.optional(e.list(v.string())) })),
          ),
          names: v.optional(e.set(v.string())),
        }),
      ),
    ),
    outline: v.optional(
      e.tree(
        v.object({
          t: e.text(),
          ref: v.optional(v.id("blocks")),
          tags: v.optional(e.list(v.string())),
        }),
      ),
    ),
    tasks: v.optional(e.tree(v.object({ t: e.text() }))),
    grid: v.optional(e.list(v.array(v.array(v.int64())))),
    label: v.optional(v.string()),
    opened: v.optional(v.union(v.bytes(), v.object({ at: v.bytes() }))),
  })
    .index("by_key", ["key"])
    .searchIndex("search_key", { searchField: "key" }),
  blocks: replicatedTable({
    key: v.string(),
    order: e.list(v.id("blocks")),
    cells: v.optional(e.list(v.object({ ref: v.id("blocks") }))),
  }).index("by_key", ["key"]),
  parents: replicatedTable({
    key: v.string(),
    n: v.number(),
    pin: v.optional(v.string()),
    ref: v.optional(v.string()),
    under: v.optional(v.string()),
    /** docs/spec/fields/lineage.yaml, Inline: a parent named as a parent and, through a union
     * with a string, as a block, so one id is walked under two tables. */
    up: v.optional(v.id("parents")),
    alias: v.optional(v.union(v.id("blocks"), v.string())),
    beside: v.optional(v.id("parents")),
    /** docs/spec/fields/lineage.yaml, Inline: parents named in a plain array. */
    trail: v.optional(v.array(v.id("parents"))),
  }).index("by_key", ["key"]),
  /** docs/spec/sync/keys.yaml, Borne: an audience row, keyless while `kind` is shared. */
  rooms: replicatedTable({
    kind: e.keyed(v.union(v.literal("shared"), v.literal("private")), "private"),
  }),
  /** docs/spec/sync/keys.yaml, Borne: a membership of a room, naming its member. */
  seats: replicatedTable({ room: v.id("rooms"), user: e.readers("room") }),
  /** docs/spec/sync/peers.yaml, Superseded: a plain count in a room's audience. */
  tallies: replicatedTable({
    room: e.audience(v.id("rooms")),
    /** docs/spec/fields/lineage.yaml, Inline: a room the tally names and is not placed in. */
    beside: v.optional(v.id("rooms")),
    /** docs/spec/fields/sealed.yaml, Rooted: plain only while its room is keyless. */
    memo: v.optional(e.sealed(v.string(), "room")),
    n: v.number(),
    // oxlint-disable-next-line unicorn/no-thenable -- docs/spec/sync/peers.yaml, Superseded: a field named `then` reads as any other
    then: v.optional(v.number()),
    /** docs/spec/sync/peers.yaml, Joined: written by a caught call alone. */
    caught: v.optional(v.number()),
  }),
  /** docs/spec/fields/log.yaml, Removed: required and optional texts named as every object's own
   * inherited methods are. */
  namesakes: replicatedTable({ n: v.number(), toString: e.text(), valueOf: v.optional(e.text()) }),
  /** docs/spec/files/hosted.yaml, Rows: a row naming a stored file. */
  filings: replicatedTable({ file: v.id("_storage") }),
});

const MODULE = "notes";
const NAMES = [
  "listed",
  "summed",
  "walked",
  "filings",
  "linked",
  "ordered",
  "upped",
  "padded",
  "wrapped",
  "bulky",
  "stored",
  "named",
  "bulked",
  "signed",
  "shadowed",
  "shadows",
  "deep",
  "deeper",
  "fallen",
  "fell",
  "wide",
  "widened",
  "nothing",
  "several",
  "siblings",
  "overran",
  "metered",
  "outlived",
  "brimmed",
  "drawing",
  "drawingOver",
  "drawingThrown",
  "drawings",
  "drew",
  "drewLate",
  "copied",
  "copies",
  "copiesPaged",
  "holes",
  "holed",
  "targets",
  "gauged",
  "staler",
  "staled",
  "unseating",
  "unseated",
  "overspending",
  "overspent",
  "oversent",
  "oversending",
  "parting",
  "parted",
  "straying",
  "strayed",
  "reread",
  "deferring",
  "strewing",
  "relayed",
  "known",
  "knownOver",
  "knowing",
  "long",
  "longer",
  "longed",
  "longest",
  "draw",
  "brims",
  "zeros",
  "zeroed",
  "taken",
  "handing",
  "weighed",
  "weighs",
  "spent",
  "polling",
  "polled",
  "drawer",
  "drawers",
  "systemed",
  "retried",
  "thrown",
  "caught",
  "repeated",
  "admitted",
  "skimmed",
  "topped",
  "branched",
  "idle",
  "budgeted",
  "count",
  "echoed",
  "omitted",
  "carried",
  "inherited",
  "paged",
  "echo",
  "insert",
  "leafed",
  "born",
  "edit",
  "write",
  "nested",
  "weighty",
  "filed",
  "filing",
  "optioned",
  "stamp",
  "peek",
  "glance",
  "remove",
  "grow",
  "large",
  "type",
  "note",
  "block",
  "split",
  "join",
  "link",
  "relink",
  "skim",
  "put",
  "blind",
  "parent",
  "aliased",
  "rank",
  "child",
  "mirror",
  "twin",
  "jot",
  "mend",
  "capped",
  "strict",
  "doubled",
  "barred",
  "denied",
  "memoing",
  "span",
  "twain",
  "press",
  "beside",
  "trim",
  "pin",
  "lay",
  "tag",
  "drained",
  "sessioned",
  "label",
  "relabel",
  "forge",
  "forgeNested",
  "opened",
  "heavy",
  "spend",
  "stride",
  "fill",
  "absorb",
  "seated",
  "bumped",
  "repointed",
  "orphaned",
  "coupled",
  "besided",
  "kindred",
  "housed",
  "restated",
  "dropped",
  "adopted",
  "isolated",
  "save",
  "restore",
  "keep",
  "seat",
  "den",
  "addressed",
  "tallied",
  "tally",
  "lodged",
  "unlodged",
  "lodge",
  "memoed",
  "planted",
  "unmemoed",
  "replanted",
  "recaught",
  "implanted",
  "rehoused",
  "relapsed",
  "misheld",
  "phantom",
  "misnamed",
  "misgot",
  "unawaited",
  "refailed",
  "outer",
  "inner",
  "fit",
  "refit",
  "fan",
  "chained",
  "relay",
  "paired",
  "still",
  "crowded",
  "swarm",
  "thenned",
  "told",
  "untallied",
  "retally",
  "counted",
  "noted",
  "recount",
  "unspelt",
  "spelt",
] as const;
const QUERIES: ReadonlySet<string> = new Set([
  "summed",
  "walked",
  "filings",
  "linked",
  "ordered",
  "upped",
  "kindred",
  "housed",
  "relay",
  "paired",
  "still",
  "crowded",
  "swarm",
  "counted",
  "noted",
  "unspelt",
  "spelt",
  "listed",
  "padded",
  "wrapped",
  "bulky",
  "stored",
  "named",
  "bulked",
  "signed",
  "shadowed",
  "shadows",
  "deep",
  "deeper",
  "fallen",
  "fell",
  "wide",
  "widened",
  "nothing",
  "several",
  "siblings",
  "overran",
  "metered",
  "outlived",
  "brimmed",
  "drawing",
  "drawingOver",
  "drawingThrown",
  "drawings",
  "copied",
  "holes",
  "holed",
  "gauged",
  "known",
  "knownOver",
  "knowing",
  "long",
  "longer",
  "draw",
  "brims",
  "zeros",
  "zeroed",
  "taken",
  "handing",
  "weighed",
  "weighs",
  "spent",
  "polling",
  "polled",
  "drawer",
  "drawers",
  "systemed",
  "retried",
  "thrown",
  "caught",
  "repeated",
  "admitted",
  "branched",
  "count",
  "echoed",
  "omitted",
  "carried",
  "inherited",
  "paged",
  "skimmed",
  "topped",
]);
const memoed = makeFunctionReference<"mutation", { tallies: string[] }, null>("notes:memoed");
const unmemoed = makeFunctionReference<"mutation", { tallies: string[] }, null>("notes:unmemoed");
/** docs/spec/fields/sealed.yaml, Rooted: a replace of `tally` with a plain memo in a room that
 * names no row, which the deployment refuses, caught; one it took throws `replaced`. */
const unroomed = async (ctx: { db: object }, tally: string): Promise<void> => {
  const replace: unknown = Reflect.get(ctx.db, "replace");
  if (typeof replace !== "function") throw new ConvexError({ code: "unreplaceable" });
  const taken = await Promise.resolve(
    Reflect.apply(replace, ctx.db, ["tallies", tally, { room: "unroomed", memo: "plain", n: 0 }]),
  ).then(
    () => true,
    () => false,
  );
  if (taken) throw new ConvexError({ code: "replaced" });
};
const refailed = makeFunctionReference<"mutation", { tally: string }, null>("notes:refailed");
/** docs/spec/sync/peers.yaml, Joined: a tally inserted in `room`, or `id`'s count set to `n`. */
type Lodged = { room: string; id?: string; n: number };
const lodged = makeFunctionReference<"mutation", Lodged, GenericId<"tallies">>("notes:lodged");
const unlodged = makeFunctionReference<"mutation", Lodged, null>("notes:unlodged");
const lodging = {
  room: v.id("rooms"),
  id: v.optional(v.id("tallies")),
  n: v.number(),
};
const droppedRef = makeFunctionReference<"mutation", { id: string }, null>("notes:dropped");
const adoptedRef = makeFunctionReference<"mutation", { parent: string; key: string }, null>(
  "notes:adopted",
);
type Fit = { room: number; target: "parent" | "same" };
const fit = makeFunctionReference<"mutation", Fit, null>("notes:fit");
const inner = makeFunctionReference<"mutation", Record<string, never>, null>("notes:inner");
const touch = makeFunctionReference<"mutation", Record<string, never>, null>("other:touch");
const peek = makeFunctionReference<"query", Record<string, never>, null>("other:peek");
const relay = makeFunctionReference<"query", Record<string, never>, null>("notes:relay");
const still = makeFunctionReference<"query", Record<string, never>, null>("notes:still");
const padListed = makeFunctionReference<"query", { pad: string }, unknown>("notes:listed");
const childed = makeFunctionReference<"mutation", { parent: string; key: string }, null>(
  "notes:child",
);
const echoedRef = makeFunctionReference<"query", Record<string, unknown>, unknown>("notes:echoed");
const echoedJob = makeFunctionReference<"mutation", Record<string, unknown>, unknown>(
  "notes:labelled",
);
const echoedBare = makeFunctionReference<"query", Record<string, never>, unknown>("notes:echoed");
const plainBare = makeFunctionReference<"query", Record<string, never>, unknown>("plain:echoed");
const plainEcho = makeFunctionReference<"mutation", Record<string, unknown>, unknown>("plain:echo");
const plainEchoed = makeFunctionReference<"query", Record<string, unknown>, unknown>(
  "plain:echoed",
);
const plainCapped = makeFunctionReference<"mutation", { key: string }, unknown[]>("plain:capped");
const count = makeFunctionReference<"query", Record<string, never>, number>("notes:count");
const padded = makeFunctionReference<"query", Record<string, Value>, unknown>("notes:padded");
const bulky = makeFunctionReference<"query", Record<string, Value>, { pad: string }>("notes:bulky");
const brimmed = makeFunctionReference<"query", Record<string, Value>, string>("notes:brimmed");
const zeros = makeFunctionReference<"query", Record<string, never>, unknown>("notes:zeros");
const taken = makeFunctionReference<"query", { s: string; size?: number }, unknown>("notes:taken");
const holes = makeFunctionReference<"query", Record<string, never>, (number | null)[]>(
  "notes:holes",
);
const draw = makeFunctionReference<"query", Record<string, never>, string>("notes:draw");
const drawing = makeFunctionReference<"query", Record<string, never>, Draw[]>("notes:drawing");
const drawingOver = makeFunctionReference<"query", Record<string, never>, Draw[]>(
  "notes:drawingOver",
);
const drawingThrown = makeFunctionReference<"query", Record<string, never>, null>(
  "notes:drawingThrown",
);
const drewLate = makeFunctionReference<
  "mutation",
  { thrown: boolean; plain?: true },
  { clock: number }
>("notes:drewLate");
const weighed = makeFunctionReference<"query", Record<string, Value>, string>("notes:weighed");
const drawer = makeFunctionReference<"query", Record<string, Value>, unknown>("notes:drawer");
const spent = makeFunctionReference<"query", Record<string, Value>, number>("notes:spent");
const polling = makeFunctionReference<"query", Record<string, Value>, number>("notes:polling");
const shadowed = makeFunctionReference<"query", Record<string, Value>, unknown>("notes:shadowed");
const deep = makeFunctionReference<"query", Record<string, Value>, unknown>("notes:deep");
const fallen = makeFunctionReference<"query", Record<string, never>, null>("notes:fallen");
const wide = makeFunctionReference<"query", Record<string, never>, unknown>("notes:wide");
const nothing = makeFunctionReference<"query", Record<string, never>, number>("notes:nothing");
const several = makeFunctionReference<"query", { s?: string }, number>("notes:several");
const unseating = makeFunctionReference<"mutation", { ids: string[]; gone: string }, null>(
  "notes:unseating",
);
const overspending = makeFunctionReference<"mutation", { key: string }, null>("notes:overspending");
const partAct = v.union(
  v.literal("call"),
  v.literal("read"),
  v.literal("schedule"),
  v.literal("other"),
  v.literal("handle"),
  v.literal("mint"),
  v.literal("own"),
);
const parting = makeFunctionReference<
  "mutation",
  { acts: Infer<typeof partAct>[]; handle: unknown },
  string
>("notes:parting");
const strayAct = v.object({
  verb: v.union(v.literal("get"), v.literal("insert"), v.literal("patch"), v.literal("replace")),
  id: v.optional(v.string()),
});
const straying = makeFunctionReference<"mutation", { acts: Infer<typeof strayAct>[] }, string>(
  "notes:straying",
);
/** The mutations of a component installed as `part`, which {@link Replay.parted} mounts. */
const partWrite: FunctionReference<"mutation", "internal"> = componentsGeneric().part.writes.write;
const partRead: FunctionReference<"mutation", "internal"> = componentsGeneric().part.writes.read;
const gauged = makeFunctionReference<"query", { id: string }, number[]>("notes:gauged");
const staler = makeFunctionReference<"mutation", { id: string }, number[]>("notes:staler");
const known = makeFunctionReference<"query", { thrown: boolean }, null>("notes:known");
const knownOver = makeFunctionReference<"query", { thrown: boolean }, null>("notes:knownOver");
const long = makeFunctionReference<"query", { shape: Long }, unknown>("notes:long");
const longed = makeFunctionReference<"mutation", { id: string; shape: Long }, unknown>(
  "notes:longed",
);
const idle = makeFunctionReference<"mutation", Record<string, never>, number>("notes:idle");
const thrown = makeFunctionReference<"query", Record<string, Value>, unknown>("notes:thrown");
const stamp = makeFunctionReference<"mutation", { key: string }, null>("notes:stamp");
const write = makeFunctionReference<"mutation", { key: string; field: string; value: Value }, null>(
  "notes:write",
);
const forged = makeFunctionReference<"mutation", { signal: number }, null>("notes:forge");
const filed = makeFunctionReference<"mutation", Record<string, never>, null>("notes:filed");
const tallied = makeFunctionReference<
  "mutation",
  { id: string; probes?: number; lazy?: Lazy },
  unknown
>("notes:tallied");
const counted = makeFunctionReference<
  "query",
  { id: string; thrown?: boolean; lazy?: Lazy; brim?: number; heavy?: string[] },
  unknown
>("notes:counted");
const noted = makeFunctionReference<"query", { id: string }, null>("notes:noted");

/** docs/spec/sync/peers.yaml, Superseded: how a nested call hands back the count it read: a
 * getter Convex's serialization runs, one under a symbol key it skips, or an `ArrayBuffer` whose
 * own `slice` it never calls. */
type Lazy = "getter" | "symbol" | "sliced";
const lazyValidator = v.optional(
  v.union(v.literal("getter"), v.literal("symbol"), v.literal("sliced")),
);

/** docs/spec/runtime/kernel.yaml, Bounded: a value as full as Convex holds one, or one past it: an
 * item, a field, an inner item, a level of nesting or, in MiB, a size, one of them halfway between
 * two hundredths. */
export const LONG = ["full", "array", "object", "inner", "nested", "large", "halfway"] as const;
type Long = (typeof LONG)[number];
const longValidator = v.union(...LONG.map((shape) => v.literal(shape)));
const lengthened = (shape: Long): Value => {
  const items = (length: number) => Array.from({ length }, (_, at) => at);
  const fields = (count: number) => Object.fromEntries(items(count).map((at) => [`f${at}`, at]));
  switch (shape) {
    case "full":
      return [items(8192), fields(1024)];
    case "array":
      return items(8193);
    case "object":
      return [fields(1025)];
    case "inner":
      return [...items(8200), items(8193)];
    case "nested":
      return Array.from({ length: 65 }).reduce<Value>((inner) => [inner], null);
    case "large":
      return "x".repeat(17 * 2 ** 20);
    case "halfway":
      return "x".repeat(16.125 * 2 ** 20 - 2);
  }
};

/** docs/spec/errors/names.yaml, Convex: the words of a refusal its handler catches as plain Convex's
 * does, a plain `Error` with no data, else the code it caught. */
const told = (error: unknown): string => {
  if (error instanceof ConvexError) return String(record(error.data)?.code);
  return error instanceof Error && !("data" in error) ? error.message : "no Error";
};

/** docs/spec/errors/names.yaml, Convex: a limit's refusal, caught in Convex's words. */
const limits = (error: unknown): string =>
  /\((?:actual|limit): |too (?:large|long) \(/.test(told(error)) ? "limitExceeded" : told(error);

/** docs/spec/runtime/kernel.yaml, Bounded: whether each shape's call answered, or what refused it. */
const lengths = async (call: (shape: Long) => Promise<unknown>): Promise<string[]> => {
  const ended: string[] = [];
  for (const shape of LONG)
    ended.push(
      await call(shape).then(
        () => "answered",
        (error: unknown) => {
          const said = error instanceof ConvexError ? record(error.data)?.message : undefined;
          return typeof said === "string" ? said : errorMessage(error);
        },
      ),
    );
  return ended;
};

/** docs/spec/mutations/nested.yaml, Serial: options Convex reads by name, as a literal, with a
 * prototype of their own, or under names no enumeration shows. */
export const optioned = <Options extends object>(
  shape: "literal" | "instance" | "hidden",
  options: Options,
): Options => {
  if (shape === "literal") return options;
  if (shape === "instance") return Object.setPrototypeOf(options, { shaped: true });
  for (const key of Reflect.ownKeys(options))
    Object.defineProperty(options, key, { enumerable: false });
  return options;
};
const shapeValidator = v.union(v.literal("literal"), v.literal("instance"), v.literal("hidden"));

/** docs/spec/mutations/nested.yaml, Serial: a call's options and the getter of an argument of its
 * that raises the limits they were read with to `raised` and then hands them others: a call takes
 * its limits by reference, then its arguments, then the limits' fields. */
export class Raiser {
  readonly options: {
    transactionLimits: Partial<Record<"databaseQueries" | "documentsWritten", number>>;
  };
  constructor(private readonly key: "databaseQueries" | "documentsWritten") {
    this.options = { transactionLimits: { [key]: 0 } };
  }
  raise(): void {
    this.options.transactionLimits[this.key] = 9;
    this.options.transactionLimits = { [this.key]: 0 };
  }
}

/** docs/spec/mutations/nested.yaml, Serial: getters that each count the reads made so far, theirs
 * included. convex-js reads an object's own fields in their order, then each field's own by name
 * (`convexToJsonInternal`). */
export class Ticks {
  #reads = 0;
  readonly tick = (): number => (this.#reads += 1);
  /** Read under `a`, then under `z`, though written the other way. */
  under(): { z: { readonly n: number }; a: { readonly n: number } } {
    return { z: this.leaf(), a: this.leaf() };
  }
  /** No Convex value under `a`, and under `z` a throw that Convex, refusing `a` first, never
   * reaches. */
  refused(): { z: { readonly n: number }; a: { readonly n: bigint } } {
    const { tick } = this;
    return {
      z: {
        get n(): never {
          tick();
          throw new ConvexError("z");
        },
      },
      a: {
        get n() {
          tick();
          return 2n ** 64n;
        },
      },
    };
  }
  get reads(): number {
    return this.#reads;
  }
  leaf(): { readonly n: number } {
    const { tick } = this;
    return {
      get n() {
        return tick();
      },
    };
  }
}

/** docs/spec/mutations/nested.yaml, Serial: how `call` ended: a throw its caller's own `try` around
 * the call catches, or its promise's. */
export const ending = async (
  call: () => Promise<unknown>,
): Promise<"answered" | "rejected" | "threw"> => {
  let made: Promise<unknown>;
  try {
    made = call();
  } catch {
    return "threw";
  }
  return await made.then(
    () => "answered",
    () => "rejected",
  );
};

/** docs/spec/mutations/nested.yaml, Serial: options whose limits throw as they are read, and ones
 * whose limit does: convex-js reads the first as it is called and the second in its promise. */
export const unreadable: readonly { readonly transactionLimits: { databaseQueries?: number } }[] = [
  {
    get transactionLimits(): never {
      throw new ConvexError("limits");
    },
  },
  {
    transactionLimits: {
      get databaseQueries(): never {
        throw new ConvexError("limit");
      },
    },
  },
];

/** docs/spec/runtime/globals.yaml, Drawn: what a run draws, the clock it reads and the snapshot it
 * names. */
interface Draw {
  readonly drew: string;
  readonly clock: number;
  readonly at: bigint;
}
class Draws {
  static of(this: void, ctx: { meta: { getSnapshotTs(): bigint } }): Draw {
    return {
      drew: `${Math.random()} ${crypto.randomUUID()}`,
      clock: Date.now(),
      at: ctx.meta.getSnapshotTs(),
    };
  }

  /** What a run draws and the clock it reads as Convex serializes them. */
  static late(this: void): { readonly drew: string; readonly clock: number } {
    return {
      get drew() {
        return `${Math.random()} ${crypto.randomUUID()}`;
      },
      get clock() {
        return Date.now();
      },
    };
  }

  /** An `Error` whose message is Convex's of a limit crossed only where the clock it reads is not
   * the one this run reads. */
  static plain(this: void): Error {
    const own = Date.now();
    return Object.defineProperty(new Error(), "message", {
      get: () => (Date.now() === own ? "own" : "This is a Convex limit"),
    });
  }

  /** A throw whose message reads the clock as its data does. */
  static thrown(this: void): ConvexError<{ readonly drew: string; readonly clock: number }> {
    return Object.defineProperty(new ConvexError(Draws.late()), "message", {
      get: () => `${Date.now()}`,
    });
  }
}

/** docs/spec/sync/pages.yaml, Nested: whose `Math.random` draw `brimmed` returns. */
const drawnValidator = v.union(v.literal("own"), v.literal("nested"));
/** docs/spec/sync/pages.yaml, Nested: a metric's count `spent` and `drawer` observe. */
const observedValidator = v.union(v.literal("used"), v.literal("left"), v.literal("queries"));

/** docs/spec/sync/pages.yaml, Nested: what a transaction's metrics count of an observation. */
class Observed {
  static of(
    this: void,
    metrics: {
      documentsRead: { used: number; remaining: number };
      databaseQueries: { used: number };
    },
    observed: "used" | "left" | "queries",
  ): number {
    return observed === "used"
      ? metrics.documentsRead.used
      : observed === "left"
        ? metrics.documentsRead.remaining
        : metrics.databaseQueries.used;
  }
}

/** docs/spec/sync/peers.yaml, Superseded */
function handedCount(lazy: Lazy | undefined, read: () => number): unknown {
  if (lazy === undefined) return read();
  if (lazy === "getter")
    return {
      get n(): number {
        return read();
      },
    };
  if (lazy === "symbol")
    return {
      get [Symbol.for("n")](): number {
        return read();
      },
    };
  const bytes = new ArrayBuffer(1);
  Object.defineProperty(bytes, "slice", { value: () => new ArrayBuffer(read() + 1) });
  return bytes;
}

/** docs/spec/sync/peers.yaml, Superseded: the count a nested call handed back, or 7 where its
 * value carries none Convex serializes. */
function handedOne(got: unknown): number {
  if (typeof got === "number") return got + 1;
  const n: unknown = typeof got === "object" && got !== null ? Reflect.get(got, "n") : undefined;
  return typeof n === "number" ? n + 1 : 7;
}
const untallied = makeFunctionReference<
  "mutation",
  { id: string; thrown: Thrown; probes?: number },
  null
>("notes:untallied");
const plainUnspelt = makeFunctionReference<"query", { thrown: Thrown }, null>("plain:unspelt");
const unspelt = makeFunctionReference<"query", { thrown: Thrown }, null>("notes:unspelt");
const plainUntallied = makeFunctionReference<"mutation", { thrown: Thrown }, null>(
  "plain:untallied",
);
const unvalidated = makeFunctionReference<"query", Record<string, never>, number>(
  "unloaded:unvalidated",
);
const plainGated = makeFunctionReference<"mutation", Record<string, never>, string>("plain:gated");
const thrownValidator = v.union(
  v.literal("error"),
  v.literal("convex"),
  v.literal("string"),
  v.literal("array"),
  v.literal("getter"),
  v.literal("date"),
  v.literal("regexp"),
  v.literal("proxy"),
  v.literal("tagged"),
  v.literal("unread"),
  v.literal("untagged"),
  v.literal("protoless"),
  v.literal("blank"),
  v.literal("read"),
  v.literal("keyless"),
  v.literal("reworded"),
);
type Thrown =
  | "error"
  | "convex"
  | "string"
  | "array"
  | "getter"
  | "date"
  | "regexp"
  | "proxy"
  | "tagged"
  | "unread"
  | "untagged"
  | "protoless"
  | "blank"
  | "read"
  | "keyless"
  | "reworded";
/** docs/spec/errors/codes.yaml, Forged: a proxy over `target` each of whose traps names itself in
 * its target's tag, which V8 spells it by: `[object trapped has,get,...]`. Its `getPrototypeOf`
 * throws. */
const trapped = (target: object): object =>
  new Proxy(
    target,
    new Proxy(
      {},
      {
        get:
          (_handler, trap) =>
          (...args: unknown[]): unknown => {
            const held: unknown = Reflect.getOwnPropertyDescriptor(
              target,
              Symbol.toStringTag,
            )?.value;
            Object.defineProperties(target, {
              constructor: { value: 0, configurable: true },
              [Symbol.toStringTag]: {
                value: `${typeof held === "string" ? `${held},` : "trapped "}${String(trap)}`,
                configurable: true,
              },
            });
            if (trap === "getPrototypeOf") throw new Error("trap");
            const reflected: unknown = Reflect.get(Reflect, trap);
            return typeof reflected === "function"
              ? Reflect.apply(reflected, Reflect, args)
              : undefined;
          },
      },
    ),
  );
/** docs/spec/errors/codes.yaml, Forged: the throw `untallied` makes, plain Convex's and Embedded's
 * alike. */
const throwing = (thrown: Thrown): Promise<never> => {
  const getter: unknown = Object.create({
    get constructor(): never {
      throw new Error("secondary");
    },
  });
  return Promise.reject(
    thrown === "error"
      ? new Error("untallied over")
      : thrown === "convex"
        ? new ConvexError({ over: "untallied" })
        : thrown === "array"
          ? []
          : thrown === "getter"
            ? getter
            : thrown === "date"
              ? new Date(0)
              : thrown === "regexp"
                ? /abc/
                : thrown === "proxy"
                  ? trapped({})
                  : thrown === "tagged"
                    ? trapped({ [Symbol.for("ConvexError")]: true, data: { over: "tagged" } })
                    : thrown === "unread"
                      ? {
                          [Symbol.for("ConvexError")]: true,
                          get data(): never {
                            throw new Error("getter");
                          },
                        }
                      : thrown === "untagged"
                        ? Object.assign(new Error("m"), { data: { over: "untagged" } })
                        : thrown === "protoless"
                          ? Object.setPrototypeOf(new Error("m"), null)
                          : thrown === "blank"
                            ? { toString: 0, [Symbol.toStringTag]: "" }
                            : thrown === "keyless"
                              ? Object.assign(new Error("m"), {
                                  ConvexErrorSymbol: {
                                    toString(): never {
                                      throw new Error("key");
                                    },
                                  },
                                })
                              : "untallied over",
  );
};
/** docs/spec/errors/names.yaml, Convex: the refusal of `call`, let through in its handler's own
 * words. */
const rewording = async (call: Promise<unknown>): Promise<never> => {
  const refused = await call.then(
    () => undefined,
    (error: unknown) => error,
  );
  if (!(refused instanceof Error)) throw new ConvexError("oracle: no refusal to reword");
  refused.message = "reworded";
  throw refused;
};
/** What a caller caught of a nested call's throw, spelled whole. */
const spelled = (caught: unknown): string =>
  caught instanceof ConvexError
    ? `ConvexError ${caught.message} ${JSON.stringify(caught.data)}`
    : caught instanceof Error
      ? `${caught.name} ${caught.message}`
      : `${typeof caught} ${String(caught)}`;
const labelled = makeFunctionReference<"mutation", { id: string; label: string }, null>(
  "notes:label",
);
const strided = makeFunctionReference<
  "mutation",
  { id: string; job: string; steps: string[] },
  null
>("notes:stride");
/** docs/spec/runtime/limits/fields.yaml, Fits: items Convex holds, past 1 MiB as rendered. */
const OVERFIT = Array.from({ length: 5000 }, () => ({ t: "t".repeat(180) }));
const overfit = (key: string) => ({
  key,
  n: 0,
  body: "",
  rich: mirrored(""),
  items: [],
  blocks: OVERFIT,
  nodes: [],
  props: {},
  meta: {},
});
const jottedBody = makeFunctionReference<"mutation", { id: string; body: string }, null>(
  "notes:jot",
);
const labelledEcho = makeFunctionReference<"mutation", { id: string; label: string }, unknown>(
  "notes:echo",
);
/** A component's function by its reference path, as `components` gives it. */
const pathed = (path: string): typeof labelled => {
  const held = { ...labelled };
  Reflect.deleteProperty(held, Symbol.for("functionName"));
  Reflect.set(held, Symbol.for("toReferencePath"), `_reference/childComponent/embedded/${path}`);
  return held;
};
/** `labelled` whose name is each of `names` in turn as it is read, then the last. */
export const shifting = (...names: string[]): typeof labelled => {
  let reads = 0;
  return Object.defineProperty({ ...labelled }, Symbol.for("functionName"), {
    get: () => names[Math.min(reads++, names.length - 1)],
  });
};

const component: EmbeddedComponent = Reflect.get(Object(componentsGeneric()), "embedded");
const getSession: FunctionReference<"query", "internal"> =
  componentsGeneric().auth.public.getSession;
const manifest = {
  notes: Object.fromEntries(
    NAMES.map((name) => [
      name,
      {
        kind: QUERIES.has(name) ? ("query" as const) : ("mutation" as const),
        placement: "replicated" as const,
        visibility: "public" as const,
      },
    ]),
  ),
};
/** docs/spec/runtime/limits/transactions.yaml, Guarded: the modules the build lists, each at a
 * call's load, as the registry charges them where its build counted none. */
const CONTEXTS = Object.fromEntries(
  [
    ...["notes", "other", "_settle"].map((module) => `${Transport.MODULE}/${module}`),
    ...["chunks", "contracts", "directory", "fields", "keyrings", "protocol", "rev", "rows"].map(
      (module) => `_reference/childComponent/embedded/${module}`,
    ),
  ].map((module) => [module, LIMITS.callIndexRanges]),
);
/** docs/spec/runtime/limits/transactions.yaml, Guarded: the bytes a loaded mask holds. */
export const MASK = new Loads(CONTEXTS).bytes;
/** docs/spec/sync/retention.yaml, Retired: the retirement an application runs. */
const retire: FunctionReference<"mutation", "internal"> =
  componentsGeneric().embedded.replicas.retire;
const embedded = defineEmbedded({
  component,
  manifest: stampManifest(
    {
      notes: manifest.notes,
      other: {
        touch: { kind: "mutation", placement: "replicated", visibility: "public" },
        peek: { kind: "query", placement: "replicated", visibility: "public" },
      },
    },
    encodeAnalysis(schema.analysis),
    CONTEXTS,
  ),
  schema,
});
const { replicated, revisions } = new Module<typeof schema>({
  component,
  analysis: encodeAnalysis(schema.analysis),
  manifest: {
    notes: Object.fromEntries(NAMES.map((name) => [name, manifest.notes[name].kind])),
    other: { touch: "mutation", peek: "query" },
  },
  contexts: CONTEXTS,
});
const history = revisions("notes");

const FIRST = {
  n: 0,
  body: "",
  rich: { marks: [], text: "" },
  items: [],
  nodes: [],
  props: {},
  meta: {},
};
/** A row giving the system's own field a value (docs/spec/runtime/schema.yaml, Reserved). */
const STRAY = { key: "stray", ...FIRST, embedded: 1 };
/** A row's first values: what an insert writes beside its key. */
export const EMPTY: Readonly<Record<Column, Value>> = FIRST;

/** What the `edit` handler asked for more writes: its argument and a mark of its own. */
export const more = (field: Column, value: Value): Value => {
  switch (field) {
    case "n":
      return Number(value) + 1;
    case "body":
      return `${typeof value === "string" ? value : ""}!`;
    case "rich": {
      const text = String(Reflect.get(Object(value), "text") ?? "");
      const marks: unknown = Reflect.get(Object(value), "marks");
      return { marks: Array.isArray(marks) ? marks : [], text: `${text}!` };
    }
    case "items":
    case "nodes":
      return [...(Array.isArray(value) ? value : []), { k: "more" }];
    case "props":
    case "meta":
      return { ...Object(value), ...(field === "props" ? { b: "more" } : { m: "more" }) };
  }
};

/** `body` with `text` typed at `pos`, or at its end where `pos` is past it: what `type` writes. */
export const typed = (body: string, pos: number, text: string): string => {
  const at = Math.min(pos, body.length);
  return `${body.slice(0, at)}${text}${body.slice(at)}`;
};

/** The rich text `mirror` writes beside the text it leaves: the same characters, unmarked. */
export const mirrored = (body: string): { marks: never[]; text: string } => ({
  marks: [],
  text: body,
});

export const HELDS: readonly Held[] = ["body", "rich", "items", "nodes", "props", "meta"];
const COLUMNS: readonly Column[] = ["n", ...HELDS];
/** A text's FNV-1a digest, the number `stamp` writes of the text it reads. */
export const stamped = (text: string): number => {
  let hash = 0x811c9dc5;
  for (let at = 0; at < text.length; at++)
    hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193) >>> 0;
  return hash;
};

/** The column `field` names. */
export const column = (field: string): Column => {
  const found = COLUMNS.find((each) => each === field);
  if (found === undefined) throw new EmbeddedInvariantError(`oracle app: no column ${field}`);
  return found;
};

/** Plain Convex's `echoed` and `echo`, declaring no arguments as `notes:echoed` and `notes:echo`
 * do, its `omitted`, `carried`, `inherited` and `paged` as the `notes` ones of those names, `retally`, what a
 * caller catches of its nested `untallied`'s throw, and `validated`, a call of a module its
 * caller's cap leaves no index range to load, or one. */
const plain = {
  echoed: queryGeneric({
    handler: async (_ctx, args: Record<string, unknown>) => await Promise.resolve(args),
  }),
  omitted: queryGeneric({
    args: {},
    handler: async (ctx) => await ctx.runQuery(plainBare),
  }),
  carried: queryGeneric({
    args: {},
    handler: async (ctx) => await ctx.runQuery(plainEchoed, { embeddedTransport: 1 }),
  }),
  inherited: queryGeneric({
    args: { toString: v.optional(v.string()) },
    handler: async (_ctx, args) => await Promise.resolve(Object.keys(args)),
  }),
  paged: queryGeneric({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) => ({
      paginationOpts,
      page: (await ctx.db.query("notes").paginate(paginationOpts)).page.length,
    }),
  }),
  echo: mutationGeneric({
    handler: async (_ctx, args: Record<string, unknown>) => await Promise.resolve(args),
  }),
  untallied: mutationGeneric({
    args: { thrown: thrownValidator },
    handler: async (_ctx, { thrown }) => await throwing(thrown),
  }),
  unspelt: queryGeneric({
    args: { thrown: thrownValidator },
    handler: async (ctx, { thrown }) =>
      await (thrown === "reworded"
        ? rewording(ctx.runQuery(echoedRef, { key: "x".repeat(LIMITS.functionArgumentBytes) }))
        : throwing(thrown)),
  }),
  spelt: queryGeneric({
    args: { thrown: thrownValidator },
    handler: async (ctx, { thrown }) =>
      spelled(
        await ctx.runQuery(plainUnspelt, { thrown }).then(
          () => undefined,
          (error: unknown) => error,
        ),
      ),
  }),
  retally: mutationGeneric({
    args: { thrown: thrownValidator },
    handler: async (ctx, { thrown }) =>
      spelled(
        await ctx.runMutation(plainUntallied, { thrown }).then(
          () => undefined,
          (error: unknown) => error,
        ),
      ),
  }),
  /** docs/spec/runtime/meta.yaml, Nested: what it catches of its call of `unloaded:unvalidated`. */
  gated: mutationGeneric({
    args: {},
    handler: async (ctx) =>
      await ctx.runQuery(unvalidated, {}).then(
        () => "answered",
        (error: unknown) => (error instanceof Error ? error.message : "untyped"),
      ),
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `gated` handed `cap` index ranges, which its call of
   * `unloaded` loads that module within or past, then a note inserted. */
  validated: mutationGeneric({
    args: { key: v.string(), cap: v.number() },
    handler: async (ctx, { key, cap }) => {
      const caught = await ctx.runMutation(
        plainGated,
        {},
        { transactionLimits: { databaseQueries: cap } },
      );
      await ctx.db.insert("notes", { key, ...FIRST });
      return caught;
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: the writes and schedules it has left, then what two
   * inserts and two schedules each answer or throw. */
  capped: mutationGeneric({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const { documentsWritten, functionsScheduled } = await ctx.meta.getTransactionMetrics();
      const out: unknown[] = [documentsWritten.remaining, functionsScheduled.remaining];
      for (const act of [
        async () => await ctx.db.insert("notes", { key, ...FIRST }),
        async () => await ctx.scheduler.runAfter(0, plainEcho, {}),
      ])
        for (let turn = 0; turn < 2; turn += 1)
          out.push(
            await act().then(
              () => "answered",
              (error: unknown) => (error instanceof Error ? error.message : "untyped"),
            ),
          );
      return out;
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: what `capped` answers handed one write and one schedule,
   * and handed one byte to write. */
  capping: mutationGeneric({
    args: { key: v.string() },
    handler: async (ctx, { key }) => [
      await ctx.runMutation(
        plainCapped,
        { key },
        { transactionLimits: { documentsWritten: 1, functionsScheduled: 1 } },
      ),
      (await ctx.runMutation(plainCapped, { key }, { transactionLimits: { bytesWritten: 1 } }))[2],
    ],
  }),
  /** docs/spec/principles.yaml, Cost: `notes:absorb`'s walk as plain Convex runs it. */
  absorb: mutationGeneric({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      for await (const row of ctx.db.query("notes").withIndex("by_key", (q) => q.eq("key", key)))
        await ctx.db.patch("notes", row._id, { n: row.n + 1 });
      return null;
    },
  }),
};

/** docs/spec/runtime/limits/transactions.yaml, Guarded: a second replicated module. */
const other = {
  touch: replicated.mutation({ args: {}, handler: async () => await Promise.resolve(null) }),
  peek: replicated.query({ args: {}, handler: async () => await Promise.resolve(null) }),
};

/** docs/spec/runtime/meta.yaml, Nested: a module only `plain:gated` calls, so that call loads it. */
const unloaded = {
  unvalidated: queryGeneric({ args: {}, handler: async () => await Promise.resolve(0) }),
};

/** The application's module of replicated functions. */
const notes = {
  listed: replicated.query({
    args: { paginationOpts: paginationOptsValidator, fail: v.boolean() },
    handler: async (ctx, { paginationOpts, fail }) => {
      if (fail) throw new ConvexError({ code: "EMBEDDED_COMMIT_INDETERMINATE" });
      return await ctx.db.query("notes").paginate(paginationOpts);
    },
  }),
  /** docs/spec/sync/pages.yaml, Unreturned: a page of rows the handler reads whole, its answer only
   * their sum, so it returns none of them. */
  summed: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) => {
      const { page } = await ctx.db.query("notes").paginate(paginationOpts);
      return page.reduce((sum, row) => sum + row.n, 0);
    },
  }),
  /** docs/spec/fields/disclosure.yaml, Returned: the notes of `key` returned as `shape` makes them. */
  walked: replicated.query({
    args: { key: v.string(), shape: v.string() },
    handler: async (ctx, { key, shape }) =>
      WALKED[shape]?.(
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", key))
          .collect(),
      ),
  }),
  /** docs/spec/sync/pages.yaml, Unreturned: the block `key` returned, its handler first, in place,
   * reversing its held `order` and naming the block itself in it (`field`) or adding a key the
   * row lacks (`key`). */
  ordered: replicated.query({
    args: {
      key: v.string(),
      mutate: v.union(v.literal("none"), v.literal("field"), v.literal("key")),
    },
    handler: async (ctx, { key, mutate }) => {
      const row = await ctx.db
        .query("blocks")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no block");
      if (mutate === "field") {
        row.order.reverse();
        row.order.push(row._id);
      }
      return mutate === "key" ? Object.assign(row, { added: 1 }) : row;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: the parent `id` returned, its handler first, in place,
   * naming the row itself at the end of its plain `trail` (`field`) or adding a key the row lacks
   * (`key`). */
  upped: replicated.query({
    args: {
      id: v.id("parents"),
      mutate: v.union(v.literal("none"), v.literal("field"), v.literal("key")),
    },
    handler: async (ctx, { id, mutate }) => {
      const row = await ctx.db.get("parents", id);
      if (row === null) throw new ConvexError("oracle: no parent");
      if (mutate === "field") row.trail?.push(row._id);
      return mutate === "key" ? Object.assign(row, { added: 1 }) : row;
    },
  }),
  /** docs/spec/principles.yaml, Authorization: a note, and nothing to a reader its `label` bars. */
  admitted: replicated.query({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      const row = await ctx.db.get("notes", id);
      return row === null || row.label === "barred" ? null : row;
    },
  }),
  /** docs/spec/queries/pagination.yaml, Grown: one row returned `times` times, so the answer holds
   * it once while the handler's value holds it every time. */
  repeated: replicated.query({
    args: { id: v.id("notes"), times: v.number() },
    handler: async (ctx, { id, times }) => {
      const row = await ctx.db.get(id);
      return Array.from({ length: times }, () => row);
    },
  }),
  /** docs/spec/queries/pagination.yaml, Single: a page read after a paginate the SDK refused its
   * count, which Convex never journaled. */
  retried: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) => {
      try {
        await ctx.db.query("notes").paginate({ ...paginationOpts, numItems: -1 });
      } catch {
        // docs/spec/queries/pagination.yaml, Single
      }
      return await ctx.db.query("notes").paginate(paginationOpts);
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: one row and `pad` characters beside it, no page. */
  bulky: replicated.query({
    args: { id: v.id("notes"), pad: v.number() },
    handler: async (ctx, { id, pad }) => ({ row: await ctx.db.get(id), pad: "x".repeat(pad) }),
  }),
  /** docs/spec/sync/pages.yaml, Sealed: the names of each note's `items` and `pad` characters
   * beside them, no collaborative field itself. */
  named: replicated.query({
    args: { ids: v.array(v.id("notes")), pad: v.number() },
    handler: async (ctx, { ids, pad }) => ({
      names: await Promise.all(
        ids.map(async (id) => ((await ctx.db.get(id))?.items ?? []).map(({ _id }) => _id)),
      ),
      pad: "x".repeat(pad),
    }),
  }),
  /** docs/spec/files/hosted.yaml, Rows: a page of filings, returned whole. */
  filings: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) =>
      await ctx.db.query("filings").paginate(paginationOpts),
  }),
  /** docs/spec/files/hosted.yaml, Rows: the filed file's URL. */
  linked: replicated.query({
    args: {},
    handler: async (ctx) => {
      const filing = await ctx.db.query("filings").first();
      return filing === null ? null : await ctx.storage.getUrl(filing.file);
    },
  }),
  /** docs/spec/storage/ids.md, Behind: a file's metadata by its id. */
  stored: replicated.query({
    args: { file: v.id("_storage") },
    handler: async (ctx, { file }) => await ctx.db.system.get(file),
  }),
  /** docs/spec/sync/pages.yaml, Caller: `listed`'s page, its handler reading the caller's
   * session and then changing the answer's `userId` (`user`) or making a call Convex Auth refuses
   * and catching it (`refused`), or reading it through a `sessionId` getter that names another
   * session on its `odd`th read alone. */
  signed: replicated.query({
    args: {
      paginationOpts: paginationOptsValidator,
      change: v.union(v.literal("none"), v.literal("user"), v.literal("refused")),
      odd: v.optional(v.number()),
    },
    handler: async (ctx, { paginationOpts, change, odd }) => {
      const sessionId = (await ctx.auth.getUserIdentity())?.subject;
      let reads = 0;
      const argued =
        odd === undefined
          ? { sessionId }
          : Object.defineProperty({}, "sessionId", {
              enumerable: true,
              get: () => (reads++ === odd ? "session-bob" : sessionId),
            });
      const read: unknown = await ctx.runQuery(getSession, argued);
      if (change === "user" && typeof read === "object" && read !== null)
        Reflect.set(read, "userId", "bob");
      if (change === "refused")
        await ctx.runQuery(getSession, { sessionId, extra: 1 }).catch(() => null);
      return await ctx.db.query("notes").paginate(paginationOpts);
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: `bulky`'s value read, its length returned. */
  bulked: replicated.query({
    args: { id: v.id("notes"), pad: v.number() },
    handler: async (ctx, args) => (await ctx.runQuery(bulky, args)).pad.length,
  }),
  /** docs/spec/sync/pages.yaml, Nested: a row edited, then the row whole. */
  shadowed: replicated.query({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      const row = await ctx.db.get(id);
      return row === null ? [] : [{ ...row, key: "edited" }, row];
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: `shadowed`'s value, returned. */
  shadows: replicated.query({
    args: { id: v.id("notes") },
    handler: async (ctx, args) => await ctx.runQuery(shadowed, args),
  }),
  /** docs/spec/sync/pages.yaml, Nested: a value `depth` arrays deep. */
  deep: replicated.query({
    args: { depth: v.number() },
    handler: async (_ctx, { depth }) => {
      let held: Value = 0;
      for (let at = 0; at < depth; at += 1) held = [held];
      return await Promise.resolve(held);
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: `deep`'s value read, 1 returned. */
  deeper: replicated.query({
    args: { depth: v.number() },
    handler: async (ctx, args) => {
      await ctx.runQuery(deep, args);
      return 1;
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: falls through its `returns: v.null()`. */
  fallen: replicated.query({
    args: {},
    returns: v.null(),
    handler: async () => {
      await Promise.resolve();
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: `fallen`'s value, compared to null. */
  fell: replicated.query({
    args: {},
    handler: async (ctx) => (await ctx.runQuery(fallen, {})) === null,
  }),
  /** docs/spec/sync/pages.yaml, Nested: one item past Convex's array length, under `v.any()`. */
  wide: replicated.query({
    args: {},
    returns: v.any(),
    handler: async () => await Promise.resolve(Array.from({ length: 8193 }, () => 0)),
  }),
  /** docs/spec/sync/pages.yaml, Nested: `wide`'s value read. */
  widened: replicated.query({
    args: {},
    handler: async (ctx) => {
      await ctx.runQuery(wide, {});
      return 1;
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: reads nothing. */
  nothing: replicated.query({ args: {}, handler: async () => await Promise.resolve(0) }),
  /** docs/spec/sync/pages.yaml, Nested: three index ranges. */
  several: replicated.query({
    args: { s: v.optional(v.string()) },
    handler: async (ctx) => {
      let found = 0;
      for (let at = 0; at < 3; at += 1)
        if (
          (await ctx.db
            .query("notes")
            .withIndex("by_key", (q) => q.eq("key", `several${at}`))
            .first()) === null
        )
          found += 1;
      return found;
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `nothing` under one index range, which its module's
   * context reads never spend, beside `several`. */
  siblings: replicated.query({
    args: {},
    handler: async (ctx) => {
      const [none] = await Promise.all([
        ctx
          .runQuery(nothing, {}, { transactionLimits: { databaseQueries: 1 } })
          .then(() => "answered", limits),
        ctx.runQuery(several, {}),
      ]);
      return none;
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: writes and reads nothing. */
  idle: replicated.mutation({ args: {}, handler: async () => await Promise.resolve(0) }),
  /** docs/spec/runtime/meta.yaml, Nested: `idle` under one index range, which its module's
   * context reads never spend. */
  budgeted: replicated.mutation({
    args: {},
    handler: async (ctx) =>
      await ctx
        .runMutation(idle, {}, { transactionLimits: { databaseQueries: 1 } })
        .then(() => "answered", limits),
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `several` under one index range. */
  overran: replicated.query({
    args: {},
    handler: async (ctx) =>
      await ctx.runQuery(several, {}, { transactionLimits: { databaseQueries: 1 } }),
  }),
  /** docs/spec/mutations/nested.yaml, Serial: the index ranges `several` spent, read after it began. */
  metered: replicated.query({
    args: {},
    handler: async (ctx) => {
      const before = (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
      const child = ctx.runQuery(several, {});
      const after = (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
      await child;
      return after - before;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: returns while `bulky` still reads. */
  outlived: replicated.query({
    args: { id: v.id("notes") },
    handler: (ctx, args) => {
      void ctx.runQuery(bulky, { ...args, pad: 0 });
      return 1;
    },
  }),
  /** docs/spec/runtime/globals.yaml, Drawn: what this run draws. */
  drawing: replicated.query({
    args: {},
    handler: async (ctx) => await Promise.resolve([Draws.of(ctx)]),
  }),
  /** docs/spec/runtime/globals.yaml, Drawn: what this run and then its nested `drawing` draw. */
  drawingOver: replicated.query({
    args: {},
    handler: async (ctx) => {
      const own = Draws.of(ctx);
      return [own, ...(await ctx.runQuery(drawing, {}))];
    },
  }),
  /** docs/spec/runtime/globals.yaml, Drawn: throws what this run draws, drawn as its throw is
   * serialized. */
  drawingThrown: replicated.query({
    args: {},
    handler: () => {
      throw Draws.thrown();
    },
  }),
  /** docs/spec/runtime/globals.yaml, Drawn: what `drawingOver` answers and `drawingThrown` throws
   * beside this run's own clock and snapshot, and `size` quotes, which its text escapes. */
  drawings: replicated.query({
    args: { size: v.number() },
    handler: async (ctx, { size }) => ({
      nested: await ctx.runQuery(drawingOver, {}),
      thrown: await ctx
        .runQuery(drawingThrown, {})
        .catch((error: unknown) =>
          error instanceof ConvexError ? { ...record(error.data), said: error.message } : null,
        ),
      clock: Date.now(),
      at: ctx.meta.getSnapshotTs(),
      pad: '"'.repeat(size),
    }),
  }),
  /** docs/spec/mutations/nested.yaml, Random: a row's label set to its run's draws around the ones
   * `drawingOver` and `drawing` make, the second started before the first settled, and the clocks a
   * `drewLate` answers and throws. */
  drew: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      const before = Math.random();
      const calls = [ctx.runQuery(drawingOver, {}), ctx.runQuery(drawing, {})];
      const after = Math.random();
      const nested = (await Promise.all(calls)).flat().map(({ drew, clock }) => [drew, clock]);
      const late = [
        (await ctx.runMutation(drewLate, { thrown: false })).clock,
        await ctx
          .runMutation(drewLate, { thrown: true })
          .catch((error: unknown) =>
            error instanceof ConvexError ? record(error.data)?.clock : null,
          ),
      ];
      await ctx.db.patch("notes", id, { label: JSON.stringify([before, after, nested, late]) });
      return null;
    },
  }),
  /** docs/spec/runtime/globals.yaml, Drawn: answers or throws what this run draws, drawn as its
   * answer or its throw is serialized. */
  drewLate: replicated.mutation({
    args: { thrown: v.boolean(), plain: v.optional(v.literal(true)) },
    handler: (_ctx, { thrown, plain }) => {
      if (plain === true) throw Draws.plain();
      if (thrown) throw Draws.thrown();
      return Draws.late();
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: how often a nested query read its argument, and what
   * two started beside it answered whose argument and whose limits changed after the calls, what
   * one answered whose argument raised its limits, how a stale one ended and what it read, and how
   * each of `unreadable` ended, and one's argument of `Ticks`, and whether one of no
   * Convex value was refused as such and how often it was read. */
  copied: replicated.query({
    args: {},
    handler: async (ctx) => {
      let ran = 0;
      const read = {
        get s() {
          ran += 1;
          return "s";
        },
      };
      const changed = { s: "s" };
      const limits = { databaseQueries: 9 };
      const options = (["literal", "instance", "hidden"] as const).map((shape) =>
        optioned(shape, { transactionLimits: limits }),
      );
      const raising = new Raiser("databaseQueries");
      const raised = {
        get s() {
          raising.raise();
          return "s";
        },
      };
      let touched = 0;
      const touching = {
        get s() {
          touched += 1;
          return "s";
        },
      };
      const stale = {
        useStaleSnapshot: true,
        get transactionLimits() {
          touched += 1;
          return {};
        },
      };
      const refused = await ending(() => ctx.runQuery(taken, touching, stale));
      const threw = [];
      for (const each of unreadable)
        threw.push(await ending(() => ctx.runQuery(taken, { s: "s" }, each)));
      const calls = [
        ctx.runQuery(taken, read),
        ctx.runQuery(taken, changed),
        ctx.runQuery(several, raised, raising.options).then(
          () => "raised",
          () => "refused",
        ),
        ...options.map(
          async (each) =>
            await ctx.runQuery(several, {}, each).then(
              () => "answered",
              () => "refused",
            ),
        ),
      ];
      changed.s = "changed";
      limits.databaseQueries = 1;
      for (const each of options) each.transactionLimits = { databaseQueries: 1 };
      const answered = await Promise.all(calls);
      const ticked = await ctx.runQuery(echoedRef, new Ticks().under());
      const unsent = new Ticks();
      const said = await ctx.runQuery(echoedRef, unsent.refused()).then(() => "answered", String);
      return {
        ran,
        answered,
        stale: [refused, touched],
        threw,
        ticked,
        unsent: [said.includes("BigInt"), unsent.reads],
      };
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: how often a nested mutation read its argument, the
   * rows a page asked beside it holds, and how often the calls read a query's stale option, which
   * a mutation's never do, what one answered whose argument raised its limits, and how each of
   * `unreadable` ended, then what a patch of `Ticks` wrote as `detail`, read before the `meta`
   * written ahead of it, and as `n`, then whether a job and a patch of no Convex value were refused as such and
   * how often the two were read, whether an insert, a replace and a patch of an absent field
   * whose name Convex refuses were made, which only a patch names, and how jobs at no time or of no function ended and
   * how often their argument was read; the row's label is then the one a nested mutation and a
   * scheduled one were each called with, though each argument and option changed after its call. */
  copies: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      let ran = 0;
      const read = {
        id,
        get label() {
          ran += 1;
          return "read";
        },
      };
      const changed = { id, label: "called" };
      const later = { id, label: "scheduled" };
      const asked = { numItems: 1, cursor: null };
      let stale = 0;
      const options = {
        transactionLimits: { databaseQueries: 9 },
        get useStaleSnapshot() {
          stale += 1;
          return true;
        },
      };
      const raising = new Raiser("documentsWritten");
      const raised = {
        id,
        get label() {
          raising.raise();
          return "raised";
        },
      };
      const threw = [];
      for (const each of unreadable)
        threw.push(await ending(() => ctx.runMutation(labelled, { id, label: "threw" }, each)));
      const raise = ctx.runMutation(labelled, raised, raising.options).then(
        () => "raised",
        () => "refused",
      );
      const calls = [
        ctx.runMutation(labelled, read),
        ctx.runMutation(labelled, changed, options),
        ctx.scheduler.runAfter(0, labelled, later),
      ];
      const paged = ctx.db
        .query("notes")
        .paginate(asked)
        .then(
          ({ page }) => page.length,
          () => 0,
        );
      changed.label = "changed";
      later.label = "changed";
      asked.numItems = 0;
      await Promise.all(calls);
      const { tick } = new Ticks();
      const ticks = new Ticks();
      const meta = {
        get m() {
          return String(ticks.tick());
        },
      };
      await ctx.db.patch("notes", id, { meta, detail: ticks.leaf() });
      await ctx.db.patch("notes", id, {
        get n() {
          return tick();
        },
      });
      const unsent = new Ticks();
      const refused = unsent.refused();
      const said = await Promise.all([
        ctx.scheduler.runAfter(0, echoedJob, refused).then(() => "answered", String),
        // @ts-expect-error -- docs/spec/runtime/client.yaml, Checked: no Convex value of its type
        ctx.db.patch("notes", id, { meta: refused.z, detail: refused.a }).then(() => "", String),
      ]);
      const unused: object = { $unused: undefined };
      const whole = { ...FIRST, key: `absent ${id}`, ...unused };
      const made = await ctx.db.insert("notes", whole).catch(() => null);
      const absent = [
        made !== null,
        await ending(async () => await ctx.db.replace("notes", made ?? id, whole)),
        await ending(async () => await ctx.db.patch("notes", id, unused)),
      ];
      if (made !== null) await ctx.db.delete("notes", made);
      const unread = new Ticks();
      const job = {
        id,
        get label() {
          unread.tick();
          return "scheduled";
        },
      };
      const early = await Promise.all([
        ending(async () => await ctx.scheduler.runAfter(-1, labelled, job)),
        // @ts-expect-error -- docs/spec/runtime/shim.yaml, Surfaced: no time, which Convex refuses
        ending(async () => await ctx.scheduler.runAt("soon", labelled, job)),
        // @ts-expect-error -- docs/spec/runtime/shim.yaml, Surfaced: no function, which Convex refuses
        ending(async () => await ctx.scheduler.runAfter(0, 5, job)),
      ]);
      const patched = await ctx.db.get(id);
      return [
        ran,
        await paged,
        stale,
        await raise,
        ...threw,
        patched?.detail?.n ?? null,
        patched?.n ?? null,
        said.every((each) => each.includes("BigInt")),
        unsent.reads,
        ...absent,
        ...early,
        unread.reads,
      ];
    },
  }),
  /** docs/spec/runtime/client.yaml, Copied: an array with a hole, which its validator is given
   * as null. */
  holes: replicated.query({
    args: {},
    returns: v.array(v.union(v.null(), v.number())),
    handler: () => {
      const list: number[] = [];
      list[1] = 7;
      return list;
    },
  }),
  /** docs/spec/runtime/client.yaml, Copied: what `holes` answered a nested call. */
  holed: replicated.query({
    args: {},
    handler: async (ctx): Promise<(number | null)[]> => await ctx.runQuery(holes, {}),
  }),
  /** docs/spec/mutations/nested.yaml, Serial: how many rows a page asked behind a nested call
   * holds, of the notes or of the two jobs it schedules, whose options, of `shape`, asked for one
   * and changed after the call. */
  copiesPaged: replicated.mutation({
    args: { id: v.id("notes"), system: v.boolean(), shape: shapeValidator },
    handler: async (ctx, { id, system, shape }) => {
      const label = { id, label: "paged" };
      const asked = optioned(shape, { numItems: 1, cursor: null });
      const calls = [
        ctx.runMutation(labelled, label),
        ctx.scheduler.runAfter(0, labelled, label),
        ctx.scheduler.runAfter(0, labelled, label),
      ];
      const paged = system
        ? ctx.db.system.query("_scheduled_functions").paginate(asked)
        : ctx.db.query("notes").paginate(asked);
      asked.numItems = 2;
      await Promise.all(calls);
      return (await paged).page.length;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: the functions its jobs name, by name and by component
   * path, whose argument makes the reference another's as it is read, then whether a nested query
   * and mutation ran the function named as they were called, their reference made another's after,
   * and a mutation the one its argument made it, and a mutation the second of a name's two reads,
   * which jobs name too, as one of an empty name does its path: convex-js resolves a job's function before its
   * arguments (`runAfterSyscallArgs`, `runAtSyscallArgs`), a nested call's after (`runUdf`). */
  targets: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      const moving = (target: object, next: object) => ({
        id,
        get label() {
          Object.assign(target, next);
          return "targeted";
        },
      });
      const jobs = [];
      for (const [first, next] of [
        [labelled, labelledEcho],
        [pathed("rows/first"), pathed("rows/next")],
      ] as const) {
        const after = { ...first };
        const at = { ...first };
        for (const job of [
          await ctx.scheduler.runAfter(0, after, moving(after, next)),
          await ctx.scheduler.runAt(0, at, moving(at, next)),
        ]) {
          jobs.push((await ctx.db.system.get("_scheduled_functions", job))?.name);
          await ctx.scheduler.cancel(job);
        }
      }
      const unnamed = Object.assign(pathed("rows/first"), { [Symbol.for("functionName")]: "" });
      const target = () => shifting("notes:label", "notes:echo");
      for (const job of [
        await ctx.scheduler.runAfter(0, target(), { id, label: "targeted" }),
        await ctx.scheduler.runAt(0, target(), { id, label: "targeted" }),
        await ctx.scheduler.runAfter(0, unnamed, { id, label: "targeted" }),
      ]) {
        jobs.push((await ctx.db.system.get("_scheduled_functions", job))?.name);
        await ctx.scheduler.cancel(job);
      }
      const shifted = await ctx.runMutation(target(), { id, label: "targeted" });
      const asked = { ...echoedRef };
      const query = ctx.runQuery(asked, {});
      Object.assign(asked, count);
      const called = { ...labelledEcho };
      const mutation = ctx.runMutation(called, { id, label: "targeted" });
      Object.assign(called, labelled);
      const made = { ...labelledEcho };
      const remade = ctx.runMutation(made, moving(made, labelled));
      return [
        ...jobs,
        typeof (await query) === "object",
        (await mutation) !== null,
        (await remade) === null,
        shifted !== null,
      ];
    },
  }),
  /** docs/spec/runtime/meta.yaml, Uncharged: the documents its transaction read as it starts and
   * once it read `id`, and the limit both count to. */
  gauged: replicated.query({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      const before = (await ctx.meta.getTransactionMetrics()).documentsRead;
      await ctx.db.get(id);
      const after = (await ctx.meta.getTransactionMetrics()).documentsRead;
      return [before.used, after.used, after.used + after.remaining];
    },
  }),
  /** docs/spec/runtime/meta.yaml, Stale: what `gauged` answers on the stale snapshot once this run
   * spent the three index ranges it is handed. */
  staler: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      for (const key of ["one", "two", "three"])
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", key))
          .first();
      return await ctx.runQuery(gauged, { id }, { useStaleSnapshot: true });
    },
  }),
  /** docs/spec/runtime/meta.yaml, Stale: past a read of each of `ids`, a row's label set to
   * the limit its own reads count to, what `gauged` answers on the stale snapshot, what `staler`
   * answers under three index ranges, and whether `counted` answers there in several chunks past
   * reads of `ids` its caller has no room to repeat. */
  staled: replicated.mutation({
    args: { id: v.id("notes"), tally: v.id("tallies"), ids: v.array(v.id("notes")) },
    handler: async (ctx, { id, tally, ids }) => {
      const { used, remaining } = (await ctx.meta.getTransactionMetrics()).documentsRead;
      for (const each of ids) await ctx.db.get(each);
      const own = await ctx.runQuery(gauged, { id }, { useStaleSnapshot: true });
      const spent = await ctx
        .runMutation(staler, { id }, { transactionLimits: { databaseQueries: 3 } })
        .catch(limits);
      const chunked = await ctx
        .runQuery(
          counted,
          { id: tally, brim: LIMITS.functionResultBytes - 2, heavy: ids },
          { useStaleSnapshot: true },
        )
        .then(() => "answered", limits);
      await ctx.db.patch("notes", id, {
        label: JSON.stringify([used + remaining, own, spent, chunked]),
      });
      return null;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Seated: two rows' bodies written and `gone` deleted, then two
   * calls of `idle`, the first seating the bodies, each one's throw caught. */
  unseating: replicated.mutation({
    args: { ids: v.array(v.id("notes")), gone: v.id("notes") },
    handler: async (ctx, { ids, gone }) => {
      for (const id of ids) await ctx.db.patch("notes", id, { body: "seated" });
      await ctx.db.delete("notes", gone);
      for (const _ of ids) await ctx.runMutation(idle, {}).catch(() => undefined);
      return null;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Seated: whether `unseating` answers within `limits`. */
  unseated: replicated.mutation({
    args: {
      ids: v.array(v.id("notes")),
      gone: v.id("notes"),
      limits: v.object({
        documentsRead: v.optional(v.number()),
        documentsWritten: v.optional(v.number()),
      }),
    },
    handler: async (ctx, { ids, gone, limits }) =>
      await ctx.runMutation(unseating, { ids, gone }, { transactionLimits: limits }).then(
        () => true,
        () => false,
      ),
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: two rows inserted and then `idle`, each
   * throw caught. */
  overspending: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      for (const _ of [0, 1])
        await ctx.db.insert("notes", { key, ...FIRST }).catch(() => undefined);
      await ctx.runMutation(idle, {}).catch(() => undefined);
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: whether `overspending` answers handed one
   * write. */
  overspent: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, args) =>
      await ctx
        .runMutation(overspending, args, { transactionLimits: { documentsWritten: 1 } })
        .then(
          () => true,
          () => false,
        ),
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `acts` in order, each a call of `part`'s mutation, of
   * its mutation that reads an index range first, or a schedule of the first, of the second, the `other` in its module,
   * or of the first by its `handle`, or a handle created, `mint` of the first and `own` of this
   * function, and whether each was let through or caught Convex's text for a limit. */
  parting: replicated.mutation({
    args: { acts: v.array(partAct), handle: v.any() },
    handler: async (ctx, { acts, handle }) => {
      const made = {
        call: () => ctx.runMutation(partWrite, {}),
        read: () => ctx.runMutation(partRead, {}),
        schedule: () => ctx.scheduler.runAfter(3_600_000, partWrite, {}),
        other: () => ctx.scheduler.runAfter(3_600_000, partRead, {}),
        handle: () => ctx.scheduler.runAfter(3_600_000, handle, {}),
        mint: () => createFunctionHandle(partWrite),
        own: () => createFunctionHandle(parting),
      };
      const answered = [];
      for (const act of acts)
        answered.push(
          await made[act]().then(
            () => "done",
            (error: unknown) =>
              errorMessage(error).includes("Too many reads") ? "refused" : errorMessage(error),
          ),
        );
      return answered.join(" ");
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `parting` handed `ranges` index ranges. */
  parted: replicated.mutation({
    args: {
      acts: v.array(partAct),
      ranges: v.number(),
      handle: v.any(),
    },
    handler: async (ctx, { acts, ranges, handle }): Promise<string> =>
      await ctx.runMutation(
        parting,
        { acts, handle },
        { transactionLimits: { databaseQueries: ranges } },
      ),
  }),
  /** docs/spec/runtime/schema.yaml, Reserved: `acts` in order, each a row read by its id or a write
   * giving `embedded` a value, and whether each was done or caught Convex's text for a limit, a
   * field its schema lacks or a row it does not hold. */
  straying: replicated.mutation({
    args: { acts: v.array(strayAct) },
    handler: async (ctx, { acts }) => {
      const answered = [];
      for (const { verb, id } of acts) {
        const made = async (): Promise<unknown> => {
          const db = Object(ctx.db);
          const given = verb === "get" ? [id] : [...(id === undefined ? ["notes"] : [id]), STRAY];
          return await Reflect.apply(Reflect.get(db, verb), db, given);
        };
        answered.push(
          await made().then(
            () => "done",
            (error: unknown) => {
              const text = errorMessage(error);
              if (text.includes("Too many reads")) return "refused";
              if (text.includes("extra field `embedded`")) return "extra";
              return text.includes(" on nonexistent document ID ") ? "missing" : text;
            },
          ),
        );
      }
      return answered.join(" ");
    },
  }),
  /** docs/spec/runtime/meta.yaml, Nested: `straying` handed `ranges` index ranges. */
  strayed: replicated.mutation({
    args: { acts: v.array(strayAct), ranges: v.number() },
    handler: async (ctx, { acts, ranges }): Promise<string> =>
      await ctx.runMutation(straying, { acts }, { transactionLimits: { databaseQueries: ranges } }),
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Carried: what it catches of a call, a query's where
   * `query`, whose arguments alone pass Convex's limit. */
  oversent: replicated.mutation({
    args: { query: v.boolean() },
    handler: async (ctx, { query }) => {
      const sent = { key: "x".repeat(LIMITS.functionArgumentBytes) };
      return await (query ? ctx.runQuery(echoedRef, sent) : ctx.runMutation(stamp, sent)).then(
        () => "answered",
        told,
      );
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Carried: a held body and the label of each of
   * `ids` written, then, where `sent`, `oversent`'s call, a query's where `query`; it throws where it catches anything but
   * that call's own refusal. */
  oversending: replicated.mutation({
    args: {
      id: v.id("notes"),
      body: v.string(),
      ids: v.array(v.id("notes")),
      sent: v.boolean(),
      query: v.boolean(),
    },
    handler: async (ctx, { id, body, ids, sent, query }) => {
      await ctx.db.patch("notes", id, { body });
      for (const each of ids) await ctx.db.patch("notes", each, { label: "deferred" });
      if (!sent) return null;
      const big = { key: "x".repeat(LIMITS.functionArgumentBytes) };
      const caught = await (
        query ? ctx.runQuery(echoedRef, big) : ctx.runMutation(stamp, big)
      ).then(() => "answered", told);
      if (!caught.startsWith("Arguments for ")) throw new ConvexError(`oracle: caught ${caught}`);
      return null;
    },
  }),
  /** docs/spec/principles.yaml, Cost: the documents a second read of `id` counts, past a revision
   * made of `of`. */
  reread: replicated.mutation({
    args: { id: v.id("notes"), of: v.id("notes") },
    handler: async (ctx, { id, of }) => {
      const row = await ctx.db.get("notes", of);
      if (row === null) return -1;
      const { _id, _creationTime, ...value } = row;
      await ctx.db.get("notes", id);
      await ctx.runMutation(component.rev.create, {
        table: "notes",
        rowId: of,
        deleted: false,
        value,
      });
      const before = await ctx.meta.getTransactionMetrics();
      await ctx.db.get("notes", id);
      const after = await ctx.meta.getTransactionMetrics();
      return after.documentsRead.used - before.documentsRead.used;
    },
  }),
  /** docs/spec/sync/pages.yaml, Caller: reads the caller's identity and answers nothing of it, or
   * throws. */
  known: replicated.query({
    args: { thrown: v.boolean() },
    handler: async (ctx, { thrown }) => {
      await ctx.auth.getUserIdentity();
      if (thrown) throw new ConvexError("known");
      return null;
    },
  }),
  /** docs/spec/sync/pages.yaml, Caller: `known`, called. */
  knownOver: replicated.query({
    args: { thrown: v.boolean() },
    handler: async (ctx, args) => await ctx.runQuery(known, args),
  }),
  /** docs/spec/sync/pages.yaml, Caller: `size` quotes, past a `known` or, `over` it, a
   * `knownOver` whose answer it drops and whose throw it catches. */
  knowing: replicated.query({
    args: { thrown: v.boolean(), over: v.boolean(), size: v.number() },
    handler: async (ctx, { thrown, over, size }) => {
      await ctx.runQuery(over ? knownOver : known, { thrown }).catch(() => null);
      return '"'.repeat(size);
    },
  }),
  /** docs/spec/runtime/kernel.yaml, Bounded: a value of `shape`. */
  long: replicated.query({
    args: { shape: longValidator },
    handler: async (_ctx, { shape }) => await Promise.resolve(lengthened(shape)),
  }),
  /** docs/spec/runtime/kernel.yaml, Bounded: how a `long` called for each shape ended. */
  longer: replicated.query({
    args: {},
    handler: async (ctx) => await lengths((shape) => ctx.runQuery(long, { shape })),
  }),
  /** docs/spec/runtime/kernel.yaml, Bounded: a value of `shape`, once a row's label names it
   * and it wrote enough rows that they show in a size that counts them. */
  longed: replicated.mutation({
    args: { id: v.id("notes"), shape: longValidator },
    handler: async (ctx, { id, shape }) => {
      await ctx.db.patch("notes", id, { label: shape });
      for (let n = 0; n < 128; n += 1) await ctx.db.insert("parents", { key: shape, n });
      return lengthened(shape);
    },
  }),
  /** docs/spec/runtime/kernel.yaml, Bounded: how a `longed` called for each shape ended. */
  longest: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) =>
      await lengths((shape) => ctx.runMutation(longed, { id, shape })),
  }),
  /** docs/spec/sync/pages.yaml, Nested: a `Math.random` draw. */
  draw: replicated.query({
    args: {},
    handler: async () => await Promise.resolve(Math.random().toFixed(16)),
  }),
  /** docs/spec/sync/pages.yaml, Nested: a row read, and `size` characters, a `Math.random` draw
   * among them where `drawn`, its own or its nested `draw`'s. */
  brimmed: replicated.query({
    args: { id: v.id("notes"), size: v.number(), drawn: v.optional(drawnValidator) },
    handler: async (ctx, { id, size, drawn }) => {
      await ctx.db.get(id);
      const drew =
        drawn === "own"
          ? Math.random().toFixed(16)
          : drawn === "nested"
            ? await ctx.runQuery(draw, {})
            : "";
      return `${drew}${"x".repeat(size - drew.length)}`;
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `brimmed` answers or refuses, caught. */
  brims: replicated.query({
    args: { id: v.id("notes"), size: v.number(), drawn: v.optional(drawnValidator) },
    handler: async (ctx, args) =>
      await ctx
        .runQuery(brimmed, args)
        .then((got) => (got.length === args.size ? "answered" : `answered ${got.length}`), limits),
  }),
  /** docs/spec/sync/pages.yaml, Nested: 256 arrays of 8,192 zeros, past Convex's return limit
   * though its JSON text is a quarter of it. */
  zeros: replicated.query({
    args: {},
    handler: async () =>
      await Promise.resolve(
        Array.from({ length: 256 }, () => Array.from({ length: 8192 }, () => 0)),
      ),
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `zeros` refuses, caught. */
  zeroed: replicated.query({
    args: {},
    handler: async (ctx) => await ctx.runQuery(zeros, {}).then(() => "answered", limits),
  }),
  /** docs/spec/sync/pages.yaml, Nested: each of `ids` read, and `size` characters. */
  weighed: replicated.query({
    args: { ids: v.array(v.id("notes")), size: v.number() },
    handler: async (ctx, { ids, size }) => {
      for (const id of ids) await ctx.db.get(id);
      return "x".repeat(size);
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `weighed` answers or refuses, caught. */
  weighs: replicated.query({
    args: { ids: v.array(v.id("notes")), size: v.number() },
    handler: async (ctx, args) => await ctx.runQuery(weighed, args).then(() => "answered", limits),
  }),
  /** docs/spec/sync/pages.yaml, Nested: what its transaction's metrics count of `observed`, past a
   * read of `other` where named and `polls` readings more, beside `pad`. */
  spent: replicated.query({
    args: {
      observed: observedValidator,
      other: v.optional(v.id("notes")),
      pad: v.optional(v.string()),
      polls: v.optional(v.number()),
    },
    handler: async (ctx, { observed, other, polls }) => {
      if (other !== undefined) await ctx.db.get(other);
      for (let at = 0; at < (polls ?? 0); at += 1) await ctx.meta.getTransactionMetrics();
      return Observed.of(await ctx.meta.getTransactionMetrics(), observed);
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: `times` readings of its transaction's metrics. */
  polling: replicated.query({
    args: { times: v.number() },
    handler: async (ctx, { times }) => {
      for (let at = 0; at < times; at += 1) await ctx.meta.getTransactionMetrics();
      return times;
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `polling` answers or refuses, caught. */
  polled: replicated.query({
    args: { times: v.number() },
    handler: async (ctx, args) => await ctx.runQuery(polling, args).then(() => "answered", limits),
  }),
  /** docs/spec/sync/pages.yaml, Nested: a row read, and `size` characters beside a getter drawing
   * `Math.random`, and where `metered` what its transaction's metrics and its nested `spent`'s,
   * past its read of `other`, count of it. */
  drawer: replicated.query({
    args: {
      id: v.id("notes"),
      size: v.number(),
      metered: v.optional(observedValidator),
      other: v.optional(v.id("notes")),
      padded: v.optional(v.number()),
      polls: v.optional(v.number()),
    },
    handler: async (ctx, { id, size, metered, other, padded, polls }) => {
      await ctx.db.get(id);
      const used =
        metered === undefined
          ? []
          : [
              Observed.of(await ctx.meta.getTransactionMetrics(), metered),
              await ctx
                .runQuery(spent, {
                  observed: metered,
                  ...(other === undefined ? {} : { other }),
                  ...(padded === undefined ? {} : { pad: "x".repeat(padded) }),
                  ...(polls === undefined ? {} : { polls }),
                })
                .catch(() => -1),
            ];
      return {
        get drew() {
          return Math.random().toFixed(16);
        },
        used,
        pad: "x".repeat(size),
      };
    },
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `drawer` answers or refuses, caught, under `read`
   * documents' `transactionLimits` where named. */
  drawers: replicated.query({
    args: {
      id: v.id("notes"),
      size: v.number(),
      metered: v.optional(observedValidator),
      other: v.optional(v.id("notes")),
      padded: v.optional(v.number()),
      polls: v.optional(v.number()),
      read: v.optional(v.number()),
    },
    handler: async (ctx, { read, ...args }) =>
      await ctx
        .runQuery(
          drawer,
          args,
          read === undefined ? undefined : { transactionLimits: { documentsRead: read } },
        )
        .then(() => "answered", limits),
  }),
  /** docs/spec/sync/pages.yaml, Nested: its argument's length, or `size` characters. */
  taken: replicated.query({
    args: { s: v.string(), size: v.optional(v.number()) },
    handler: async (_ctx, { s, size }) =>
      await Promise.resolve(size === undefined ? s.length : "x".repeat(size)),
  }),
  /** docs/spec/sync/pages.yaml, Nested: what `taken` answers or refuses of `pad` characters,
   * caught. */
  handing: replicated.query({
    args: { pad: v.number(), size: v.optional(v.number()) },
    handler: async (ctx, { pad, size }) =>
      await ctx
        .runQuery(taken, { s: "x".repeat(pad), ...(size === undefined ? {} : { size }) })
        .then(() => "answered", limits),
  }),
  /** docs/spec/mutations/nested.yaml, Serial: whether `several` had answered when a system read
   * started after it answered. */
  systemed: replicated.query({
    args: {},
    handler: async (ctx) => {
      let answered = false;
      const child = ctx.runQuery(several, {}).then(() => {
        answered = true;
      });
      await ctx.db.system.query("_scheduled_functions").first();
      const seen = answered;
      await child;
      return seen;
    },
  }),
  /** docs/spec/queries/pagination.yaml, Single: a page read, then a throw. */
  thrown: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) => {
      await ctx.db.query("notes").paginate(paginationOpts);
      throw new ConvexError("thrown after its page");
    },
  }),
  /** docs/spec/queries/pagination.yaml, Single: `thrown` called and its throw caught, then a page,
   * which Convex runs since a throwing call's journal never joins its caller's. */
  caught: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, args) => {
      try {
        await ctx.runQuery(thrown, args);
      } catch {
        // docs/spec/queries/pagination.yaml, Single
      }
      return await ctx.db.query("notes").paginate(args.paginationOpts);
    },
  }),
  /** docs/spec/queries/pagination.yaml, Single: `padded`'s page, read by a nested query. */
  wrapped: replicated.query({
    args: { paginationOpts: paginationOptsValidator, pad: v.number() },
    handler: async (ctx, args) => await ctx.runQuery(padded, args),
  }),
  /** docs/spec/sync/pages.yaml, Text: a page of `notes` beside `pad` characters a row it
   * returns, so its value can sit just within Convex's return limit while its answer does not;
   * with `drawn`, beside what its run draws (docs/spec/queries/pagination.yaml, Pass). */
  padded: replicated.query({
    args: {
      paginationOpts: paginationOptsValidator,
      pad: v.number(),
      twice: v.optional(v.array(v.string())),
      search: v.optional(v.string()),
      drawn: v.optional(v.boolean()),
    },
    handler: async (ctx, { paginationOpts, pad, twice, search, drawn }) => {
      const notes = ctx.db.query("notes");
      let asked = 0;
      const read = await (
        search !== undefined
          ? notes.withSearchIndex("search_key", (q) => q.search("key", search))
          : twice !== undefined
            ? notes.withIndex("by_key", (q) => q.gte("key", twice[asked++] ?? ""))
            : notes
      ).paginate(paginationOpts);
      const padding = "x".repeat(pad * read.page.length);
      if (drawn !== true) return { ...read, pad: padding };
      return { ...read, pad: padding, drawn: [Math.random(), crypto.randomUUID()] };
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Text: index ranges until the metrics it is shown
   * leave none, then nothing, a page, whose ranges count toward Convex's limits alone (Query), or
   * one range more, answering `within` where those metrics never pass Convex's limit. */
  topped: replicated.query({
    args: { beyond: v.union(v.literal("nothing"), v.literal("page"), v.literal("range")) },
    handler: async (ctx, { beyond }) => {
      const ranges = async () => (await ctx.meta.getTransactionMetrics()).databaseQueries;
      const skim = async (at: number) =>
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `top${at}`))
          .first();
      let at = 0;
      while ((await ranges()).remaining > 0) await skim((at += 1));
      if (beyond === "page") await ctx.db.query("notes").paginate({ numItems: 1, cursor: null });
      if (beyond === "range") await skim((at += 1));
      const { used, remaining } = await ranges();
      return used <= LIMITS.indexRanges && used + remaining <= LIMITS.indexRanges
        ? "within"
        : `used ${used}, remaining ${remaining}`;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Query: the handler's own index ranges at
   * `PAGE_LIMITS`, then a page, whose ranges count toward Convex's limits alone, and with
   * `sibling` one range more of its own, read while the page reads. */
  skimmed: replicated.query({
    args: { paginationOpts: paginationOptsValidator, sibling: v.boolean() },
    handler: async (ctx, { paginationOpts, sibling }) => {
      const skim = async (key: string) =>
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", key))
          .first();
      for (let at = 0; at < LIMITS.indexRanges - LIMITS.pageIndexRanges; at += 1)
        await skim(`skim${at}`);
      const [page] = await Promise.all([
        ctx.db.query("notes").paginate(paginationOpts),
        sibling ? skim("sibling") : null,
      ]);
      return page;
    },
  }),
  /** docs/spec/sync/pages.yaml, Text: `pad` characters for each of up to two notes under
   * `prefix`, reading the caller's identity only once three are there. */
  branched: replicated.query({
    args: { prefix: v.string(), pad: v.number() },
    handler: async (ctx, { prefix, pad }) => {
      const notes = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.gte("key", prefix).lt("key", `${prefix}~`))
        .take(3);
      if (notes.length === 3) await ctx.auth.getUserIdentity();
      return "x".repeat(pad * (notes.length === 3 ? 1 : notes.length));
    },
  }),
  count: replicated.query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("notes").take(100)).length,
  }),
  echoed: replicated.query({
    handler: async (_ctx, args: Record<string, unknown>) => await Promise.resolve(args),
  }),
  /** A nested query whose arguments are omitted, which Convex answers as `{}`. */
  omitted: replicated.query({
    args: {},
    handler: async (ctx) => await ctx.runQuery(echoedBare),
  }),
  /** A nested query handed an argument named as the transport's own field. */
  carried: replicated.query({
    args: {},
    handler: async (ctx) => await ctx.runQuery(echoedRef, { embeddedTransport: 1 }),
  }),
  /** An optional argument named as a property every object inherits. */
  inherited: replicated.query({
    args: { toString: v.optional(v.string()) },
    handler: async (_ctx, args) => await Promise.resolve(Object.keys(args)),
  }),
  /** A paginated query that answers the `paginationOpts` its handler saw beside its page. */
  paged: replicated.query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) => ({
      paginationOpts,
      page: (await ctx.db.query("notes").paginate(paginationOpts)).page.length,
    }),
  }),
  echo: replicated.mutation({
    handler: async (_ctx, args: Record<string, unknown>) => await Promise.resolve(args),
  }),
  insert: replicated.mutation({
    args: { key: v.string(), fail: v.optional(v.boolean()) },
    handler: async (ctx, { key, fail }) => {
      await ctx.db.insert("notes", { key, ...FIRST });
      if (fail === true) throw new ConvexError("oracle: the insert is refused");
      return null;
    },
  }),
  /** docs/spec/queries/pagination.yaml, Single: a mutation's own reads are any number. */
  leafed: replicated.mutation({
    args: {},
    handler: async (ctx) => {
      const first = await ctx.db.query("notes").paginate({ numItems: 1, cursor: null });
      const second = await ctx.db.query("notes").paginate({ numItems: 1, cursor: null });
      return first.page.length + second.page.length;
    },
  }),
  born: replicated.mutation({
    args: { key: v.string(), field: v.string(), value: v.any() },
    handler: async (ctx, { key, field, value }) => {
      const id = await ctx.db.insert("notes", { key, ...FIRST });
      const named = field === BLOCKS || field === REFS || field === OUTLINE ? field : column(field);
      await ctx.db.patch("notes", id, { [named]: value });
      return null;
    },
  }),
  edit: replicated.mutation({
    args: {
      key: v.string(),
      field: v.string(),
      value: v.any(),
      query: v.optional(v.union(v.literal("before"), v.literal("after"))),
      more: v.optional(v.boolean()),
    },
    handler: async (ctx, args) => {
      if (args.query === "before") await ctx.runQuery(count, {});
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", args.key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      if (args.field === BLOCKS || args.field === GRID)
        await ctx.db.patch("notes", row._id, { [args.field]: args.value });
      else {
        const field = column(args.field);
        await ctx.db.patch("notes", row._id, {
          [field]: args.more === true ? more(field, args.value) : args.value,
        });
      }
      if (args.query === "after") await ctx.runQuery(count, {});
      return null;
    },
  }),
  write: replicated.mutation({
    args: { key: v.string(), field: v.string(), value: v.any() },
    handler: async (ctx, { key, field, value }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", row._id, { [column(field)]: value, n: row.n + 1 });
      return null;
    },
  }),
  nested: replicated.mutation({
    args: { key: v.string(), field: v.string(), value: v.any() },
    handler: async (ctx, { key, field, value }) => {
      const before = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (before === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", before._id, { n: before.n + 10 });
      await ctx.runMutation(write, { key, field, value });
      const after = await ctx.db.get("notes", before._id);
      if (after === null) throw new ConvexError("oracle: the nested call deleted the note");
      await ctx.db.patch("notes", before._id, { n: after.n + 100 });
      return null;
    },
  }),
  stamp: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", row._id, { n: stamped(row.body) });
      return null;
    },
  }),
  peek: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const before = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (before === null) throw new ConvexError("oracle: no note");
      await ctx.runMutation(stamp, { key });
      const after = await ctx.db.get("notes", before._id);
      if (after === null) throw new ConvexError("oracle: the nested call deleted the note");
      await ctx.db.patch("notes", before._id, { n: after.n + 1 });
      return null;
    },
  }),
  glance: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.runQuery(count, {}, { useStaleSnapshot: true });
      await ctx.db.patch("notes", row._id, { n: row.n + 7 });
      return null;
    },
  }),
  fill: replicated.mutation({
    args: { key: v.string(), count: v.number() },
    handler: async (ctx, { key, count }) => {
      for (let at = 0; at < count; at += 1) await ctx.db.insert("notes", { key, ...FIRST });
      return null;
    },
  }),
  /** docs/spec/mutations/replay.yaml, Owned: a replaced row reads back as Convex stores it, with
   * no symbol key and no object the handler can still change, and so does a patched one. */
  isolated: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      const { _id, _creationTime, ...fields } = row;
      const detail = { n: 1 };
      Reflect.set(detail, Symbol("oracle"), { n: 1 });
      const next = { ...fields, detail };
      Reflect.set(next, Symbol("oracle"), { n: 1 });
      await ctx.db.replace("notes", _id, next);
      detail.n = 2;
      const read = await ctx.db.get("notes", _id);
      const symbols = [read, read?.detail].flatMap((held) =>
        held === null || held === undefined ? [] : Object.getOwnPropertySymbols(held),
      );
      if (read?.detail?.n !== 1 || symbols.length > 0)
        throw new ConvexError(
          `oracle: a replaced row read back detail ${JSON.stringify(read?.detail)} and ${symbols.length} symbol keys`,
        );
      const patched = { n: 3 };
      await ctx.db.patch("notes", _id, { detail: patched });
      patched.n = 4;
      const after = await ctx.db.get("notes", _id);
      if (after?.detail?.n !== 3)
        throw new ConvexError(
          `oracle: a patched row read back detail ${JSON.stringify(after?.detail)}, changed after its patch`,
        );
      return null;
    },
  }),
  /** docs/spec/principles.yaml, Cost: `count` tallies in one shared room, inserted by a hosted run. */
  seated: replicated.mutation({
    args: { count: v.number() },
    handler: async (ctx, { count }) => {
      const room = await ctx.db.insert("rooms", { kind: "shared" });
      for (let at = 0; at < count; at += 1) await ctx.db.insert("tallies", { room, n: 0 });
      return room;
    },
  }),
  /** docs/spec/principles.yaml, Cost: each tally of `room` patched in its plain `n` alone. */
  bumped: replicated.mutation({
    args: { room: v.id("rooms") },
    handler: async (ctx, { room }) => {
      for await (const tally of ctx.db.query("tallies"))
        if (tally.room === room) await ctx.db.patch("tallies", tally._id, { n: tally.n + 1 });
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: each tally of `rooms` patched with the room it names. */
  restated: replicated.mutation({
    args: { rooms: v.array(v.id("rooms")) },
    handler: async (ctx, { rooms }) => {
      const named = new Set<string>(rooms);
      for await (const tally of ctx.db.query("tallies"))
        if (named.has(tally.room)) await ctx.db.patch("tallies", tally._id, { room: tally.room });
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: each tally of `from` names `into` instead, bumped in
   * its plain `n`, as the notes demo's merge points each child at its new parent and order. */
  repointed: replicated.mutation({
    args: { from: v.id("rooms"), into: v.id("rooms"), touched: v.boolean() },
    handler: async (ctx, { from, into, touched }) => {
      let at = 0;
      for await (const tally of ctx.db.query("tallies")) {
        if (tally.room !== from) continue;
        if (touched && at === 1) await ctx.db.delete("rooms", into);
        await ctx.db.patch("tallies", tally._id, { room: into, n: tally.n + 1 });
        at += 1;
      }
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: `parent`, named by `before`, deleted here or by a
   * nested call, then named by `after`, written here or by a nested call, which names a row no
   * longer there. */
  orphaned: replicated.mutation({
    args: {
      parent: v.id("parents"),
      key: v.string(),
      nested: v.boolean(),
      adopts: v.boolean(),
    },
    handler: async (ctx, { parent, key, nested, adopts }) => {
      await ctx.db.insert("parents", { key, n: 1, up: parent });
      if (nested) await ctx.runMutation(droppedRef, { id: parent });
      else await ctx.db.delete("parents", parent);
      if (adopts) await ctx.runMutation(adoptedRef, { parent, key });
      else await ctx.db.insert("parents", { key, n: 2, up: parent });
      return null;
    },
  }),
  /** docs/spec/mutations/admission.yaml, Marked: one record's inserts into two tables. */
  coupled: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      await ctx.db.insert("notes", { key, ...FIRST });
      await ctx.db.insert("parents", { key, n: 0 });
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: row `id` names `parent` in `field`, and no longer in
   * `up` where the call `moves` it. */
  besided: replicated.mutation({
    args: {
      id: v.id("parents"),
      parent: v.id("parents"),
      field: v.union(v.literal("beside"), v.literal("alias")),
      moves: v.boolean(),
    },
    handler: async (ctx, { id, parent, field, moves }) => {
      await ctx.db.patch("parents", id, { [field]: parent, ...(moves ? { up: undefined } : {}) });
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: the parents of `key`, whole. */
  kindred: replicated.query({
    args: { key: v.string() },
    handler: async (ctx, { key }) =>
      await ctx.db
        .query("parents")
        .withIndex("by_key", (q) => q.eq("key", key))
        .collect(),
  }),
  /** docs/spec/fields/lineage.yaml, Inline: the tallies of `room`, whole. */
  housed: replicated.query({
    args: { room: v.id("rooms") },
    handler: async (ctx, { room }) =>
      (await ctx.db.query("tallies").collect()).filter((tally) => tally.room === room),
  }),
  /** docs/spec/fields/lineage.yaml, Inline: the nested write {@link orphaned} calls. */
  adopted: replicated.mutation({
    args: { parent: v.id("parents"), key: v.string() },
    handler: async (ctx, { parent, key }) => {
      await ctx.db.insert("parents", { key, n: 2, up: parent });
      return null;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: the nested deletion {@link orphaned} calls. */
  dropped: replicated.mutation({
    args: { id: v.id("parents") },
    handler: async (ctx, { id }) => {
      await ctx.db.delete("parents", id);
      return null;
    },
  }),
  /** docs/spec/mutations/replay.yaml, Owned: the notes demo's merge, one patch a row read. */
  absorb: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      for await (const row of ctx.db.query("notes").withIndex("by_key", (q) => q.eq("key", key)))
        await ctx.db.patch("notes", row._id, { n: row.n + 1 });
      return null;
    },
  }),
  grow: replicated.mutation({
    args: { key: v.string(), k: v.string() },
    handler: async (ctx, { key, k }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", row._id, { items: [...row.items, { k }] });
      return null;
    },
  }),
  large: replicated.mutation({
    args: { keys: v.array(v.string()), writes: v.number() },
    handler: async (ctx, { keys, writes }) => {
      const rows = [];
      for (const key of keys) {
        const row = await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", key))
          .unique();
        if (row === null) throw new ConvexError("oracle: no note");
        rows.push(row);
      }
      for (const row of rows.slice(0, writes))
        await ctx.db.patch("notes", row._id, { body: `${row.body}!` });
      const first = rows[0];
      if (first === undefined) return null;
      await ctx.runMutation(write, { key: first.key, field: "body", value: `${first.body}!?` });
      const after = await ctx.db.get("notes", first._id);
      if (after === null) throw new ConvexError("oracle: the nested call deleted the note");
      await ctx.db.patch("notes", first._id, { n: after.n + 1 });
      return null;
    },
  }),
  type: replicated.mutation({
    args: { key: v.string(), pos: v.number(), text: v.string() },
    handler: async (ctx, { key, pos, text }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", row._id, { body: typed(row.body, pos, text) });
      return null;
    },
  }),
  mirror: replicated.mutation({
    args: { key: v.string(), pos: v.number(), text: v.string() },
    handler: async (ctx, { key, pos, text }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      const body = typed(row.body, pos, text);
      await ctx.db.patch("notes", row._id, { body, rich: mirrored(body) });
      return null;
    },
  }),
  twin: replicated.mutation({
    args: {
      id: v.id("notes"),
      ...Object.fromEntries(
        ["rich", "gloss", ...GLOSSES].map((field) => [field, v.optional(v.any())]),
      ),
    },
    handler: async (ctx, { id, ...values }) => {
      await ctx.db.patch("notes", id, values);
      return null;
    },
  }),
  jot: replicated.mutation({
    args: {
      id: v.id("notes"),
      label: v.optional(v.string()),
      ...Object.fromEntries(["body", NOTE, ...TEXTS].map((field) => [field, v.optional(e.text())])),
    },
    handler: async (ctx, { id, ...values }) => {
      await ctx.db.patch("notes", id, values);
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Snapshot: `jot`, by a nested call alone. */
  relayed: replicated.mutation({
    args: { id: v.id("notes"), body: e.text() },
    handler: async (ctx, args) => {
      await ctx.runMutation(jottedBody, args);
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Hold: a held text written where its row still stands. */
  mend: replicated.mutation({
    args: { id: v.id("notes"), body: v.string() },
    handler: async (ctx, { id, body }) => {
      if ((await ctx.db.get("notes", id)) !== null) await ctx.db.patch("notes", id, { body });
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Prepared: a write of a held body its handler cuts to `most`
   * characters. */
  capped: replicated.mutation({
    args: { id: v.id("notes"), body: v.string(), most: v.number() },
    handler: async (ctx, { id, body, most }) => {
      await ctx.db.patch("notes", id, { body: body.slice(0, most) });
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Replay: a write whose argument nears Convex's
   * argument limit. */
  weighty: replicated.mutation({
    args: { pad: v.array(v.string()) },
    handler: async () => null,
  }),
  /** docs/spec/files/storage.yaml, Replayed: a file a nested call stores. */
  filed: replicated.mutation({
    args: {},
    handler: async (ctx) => {
      await ctx.storage.store(new Blob(["oracle"]));
      return null;
    },
  }),
  /** docs/spec/queries/watches.yaml, Arguments: a write whose every argument is optional. */
  optioned: replicated.mutation({
    args: {
      pin: v.optional(v.string()),
      file: v.optional(v.id("_storage")),
      parents: v.optional(v.array(v.id("parents"))),
    },
    handler: async (ctx, { pin = "none" }) => {
      await ctx.db.insert("parents", { key: "optioned", n: 0, pin });
      return null;
    },
  }),
  filing: replicated.mutation({
    args: {},
    handler: async (ctx) => {
      await ctx.runMutation(filed, {});
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a held body set beside a plain memo in `tally`'s
   * room, refused by the crossing's audit where that room is unrooted. */
  memoing: replicated.mutation({
    args: { id: v.id("notes"), body: v.string(), tally: v.id("tallies") },
    handler: async (ctx, { id, body, tally }) => {
      await ctx.db.patch("notes", id, { body });
      await ctx.db.patch("tallies", tally, { memo: await ctx.open([], () => "plain") });
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Prepared: a write of a held body refused unless it grows the
   * row's body, which a device's stale view of it does not. */
  strict: replicated.mutation({
    args: { id: v.id("notes"), body: v.string() },
    handler: async (ctx, { id, body }) => {
      const row = await ctx.db.get("notes", id);
      if (body.length <= String(row?.body ?? "").length)
        throw new ConvexError("a body that shrank");
      await ctx.db.patch("notes", id, { body });
      return null;
    },
  }),
  /** docs/spec/fields/base.yaml, Declared: one argument written to two held texts of a row. */
  doubled: replicated.mutation({
    args: { id: v.id("notes"), body: v.string() },
    handler: async (ctx, { id, body }) => {
      await ctx.db.patch("notes", id, { body, [TEXTS[0]]: body });
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Unshown: a write of a held body by a caller its note's `label` bars,
   * whom the application refuses, answers without writing (`drop`), once it has checked the body it was sent. */
  barred: replicated.mutation({
    args: { id: v.id("notes"), body: v.string(), most: v.number(), by: v.string() },
    handler: async (ctx, { id, body, most, by }) => {
      if (body.length > most) throw new ConvexError("TOO_LONG");
      const row = await ctx.db.get("notes", id);
      if (row?.label === "barred" && by === "drop") return null;
      if (row?.label === "barred") throw new ConvexError("NOT_A_MEMBER");
      await ctx.db.patch("notes", id, { body });
      return null;
    },
  }),
  /** docs/spec/mutations/admission.yaml, Slot: a refusal whose receipt holds the caller's `data`. */
  denied: replicated.mutation({
    args: { data: v.string() },
    handler: async (_ctx, { data }) => {
      throw new ConvexError(data);
    },
  }),
  tag: replicated.mutation({
    args: { key: v.string(), id: v.id("notes"), body: v.string() },
    handler: async (ctx, { key, id, body }) => {
      await ctx.db.insert("parents", { key, n: 0 });
      await ctx.db.patch("notes", id, { body });
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Hold: the caller's session read twice, its first answer changed
   * between them, each read its own value as plain Convex's is; and read with an argument
   * Convex Auth's validator refuses, which throws as plain Convex's call does. */
  sessioned: replicated.mutation({
    args: {},
    handler: async (ctx) => {
      const sessionId = (await ctx.auth.getUserIdentity())?.subject;
      const first: unknown = await ctx.runQuery(getSession, { sessionId });
      const user: unknown = Reflect.get(Object(first), "userId");
      if (typeof first === "object" && first !== null) Reflect.set(first, "userId", "changed");
      const second: unknown = await ctx.runQuery(getSession, { sessionId });
      if (typeof user !== "string" || Reflect.get(Object(second), "userId") !== user)
        throw new ConvexError("oracle: the second session read is the first one changed");
      const served = await ctx.runQuery(getSession, { sessionId, extra: 1 }).then(
        () => true,
        () => false,
      );
      if (served) throw new ConvexError("oracle: a session read Convex Auth refuses was answered");
      return null;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Seated: a held body and the label of each of `ids` written,
   * then `reads` rows read, each one's throw caught, then each of `padding` its limit leaves `room`
   * bytes of reads past. */
  deferring: replicated.mutation({
    args: {
      id: v.id("notes"),
      body: v.string(),
      ids: v.array(v.id("notes")),
      reads: v.number(),
      padding: v.array(v.id("parents")),
      room: v.number(),
    },
    handler: async (ctx, { id, body, ids, reads, padding, room }) => {
      await ctx.db.patch("notes", id, { body });
      for (const each of ids) await ctx.db.patch("notes", each, { label: "deferred" });
      for (let at = 0; at < reads; at += 1) await ctx.db.get("notes", id).catch(() => null);
      for (const each of padding) {
        const { remaining } = (await ctx.meta.getTransactionMetrics()).bytesRead;
        if (remaining - 2 * PADDING < room) break;
        await ctx.db.get("parents", each);
      }
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Replay: one held body written into each of `ids`,
   * then its own device `retired` where it names one, then `reads` index ranges of its own read. */
  strewing: replicated.mutation({
    args: {
      ids: v.array(v.id("notes")),
      body: v.string(),
      reads: v.number(),
      retired: v.optional(v.string()),
    },
    handler: async (ctx, { ids, body, reads, retired }) => {
      for (const id of ids) await ctx.db.patch("notes", id, { body });
      if (retired !== undefined) await ctx.runMutation(retire, { replica: retired });
      for (let at = 0; at < reads; at += 1)
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `strewn${at}`))
          .first();
      return null;
    },
  }),
  /** docs/spec/fields/log.yaml, Hold: `tag`'s writes, then its transaction spent to within `room`
   * index ranges and a throw, or past them to its own limit's refusal where `room` is 0. */
  drained: replicated.mutation({
    args: { key: v.string(), id: v.id("notes"), body: v.string(), room: v.number() },
    handler: async (ctx, { key, id, body, room }) => {
      await ctx.db.insert("parents", { key, n: 0 });
      await ctx.db.patch("notes", id, { body });
      for (let at = 0; ; at += 1) {
        if (room > 0 && (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining <= room)
          throw new ConvexError("oracle: the drained run is refused");
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `drained${at}`))
          .first();
      }
    },
  }),
  label: replicated.mutation({
    args: { id: v.id("notes"), label: v.string() },
    handler: async (ctx, { id, label }) => {
      await ctx.db.patch("notes", id, { label });
      return null;
    },
  }),
  relabel: replicated.mutation({
    args: { id: v.id("notes"), label: v.string() },
    handler: async (ctx, args) => {
      await ctx.runMutation(labelled, args);
      return null;
    },
  }),
  forge: replicated.mutation({
    args: { signal: v.number() },
    handler: async (_ctx, { signal }) => {
      throw new ConvexError(FORGED[signal] ?? null);
    },
  }),
  forgeNested: replicated.mutation({
    args: { signal: v.number() },
    handler: async (ctx, args) => {
      await ctx.runMutation(forged, args);
      return null;
    },
  }),
  opened: replicated.mutation({
    args: { key: v.string(), nested: v.boolean() },
    handler: async (ctx, { key, nested }) => {
      const at = await ctx.open([new ArrayBuffer(1)], ([held]) => held);
      await ctx.db.insert("notes", { key, ...FIRST, opened: nested ? { at } : at });
      return null;
    },
  }),
  heavy: replicated.mutation({
    args: { key: v.string(), room: v.number(), value: v.number() },
    handler: async (ctx, { key, room, value }) => {
      for (
        let left = (await ctx.meta.getTransactionMetrics()).bytesWritten.remaining - room;
        left > PADDED;
        left = (await ctx.meta.getTransactionMetrics()).bytesWritten.remaining - room
      )
        await ctx.db.insert("parents", {
          key,
          n: 0,
          pin: "p".repeat(Math.min(left - PADDED, LIMITS.documentBytes / 2)),
        });
      return "v".repeat(value);
    },
  }),
  spend: replicated.mutation({
    args: { key: v.string(), room: v.number(), body: v.optional(v.string()) },
    handler: async (ctx, { key, room, body }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `spend${at}`))
          .first();
      if (body === undefined) await ctx.db.delete("notes", row._id);
      else await ctx.db.patch("notes", row._id, { body });
      return null;
    },
  }),
  /** docs/spec/sync/push.yaml, Refused: a row written by a script of steps, each reading the row
   * as the steps and the records before it left it, so what one record leaves shows in the next. */
  stride: replicated.mutation({
    args: {
      id: v.id("notes"),
      steps: v.array(v.string()),
      body: v.optional(v.string()),
      job: v.id("_scheduled_functions"),
      file: v.optional(v.id("_storage")),
    },
    handler: async (ctx, { id, steps, body, job, file }) => {
      if (body !== undefined && !steps.includes("skip")) await ctx.db.patch("notes", id, { body });
      for (const step of steps) {
        const row = await ctx.db.get("notes", id);
        if (row === null) throw new ConvexError("oracle: no note");
        const label = row.label ?? "";
        switch (step) {
          case "mark":
            await ctx.db.patch("notes", id, { label: `${label}m` });
            break;
          // Convex writes no document for a patch that changes nothing.
          case "same":
            await ctx.db.patch("notes", id, { n: row.n, label: row.label });
            break;
          case "add":
            await ctx.db.patch("notes", id, { n: row.n + 1 });
            break;
          case "copy":
            await ctx.db.patch("notes", id, { label: `${label}<${row.n}:${row.body.length}>` });
            break;
          case "append":
            await ctx.db.patch("notes", id, {
              blocks: [...(row.blocks ?? []), { t: `b${row.blocks?.length ?? 0}` }],
            });
            break;
          case "name": {
            const last = row.blocks?.at(-1);
            await ctx.db.patch("notes", id, { label: `${label}[${last?._id ?? "none"}]` });
            break;
          }
          case "find": {
            const found = await ctx.db
              .query("notes")
              .withIndex("by_key", (q) => q.eq("key", row.key))
              .unique();
            await ctx.db.patch("notes", id, { label: `${label}(${found?.label?.length ?? 0})` });
            break;
          }
          case "ask":
            await ctx.runQuery(count, {});
            break;
          case "echo":
            await ctx.runQuery(echoedBare);
            break;
          case "drop":
            await ctx.db.patch("notes", id, { note: undefined });
            break;
          case "insert":
            await ctx.db.insert("parents", { key: row.key, n: row.n });
            break;
          case "born": {
            const made = await ctx.db.insert("parents", { key: row.key, n: 100 });
            const parent = await ctx.db.get("parents", made);
            await ctx.db.patch("parents", made, { n: (parent?.n ?? 0) + 1 });
            break;
          }
          case "call":
            await ctx.runMutation(labelled, { id, label: `${label}c` });
            break;
          case "cancel": {
            const held = await ctx.db.system.get("_scheduled_functions", job);
            if (held?.state.kind !== "pending") throw new ConvexError("oracle: canceled");
            await ctx.scheduler.cancel(job);
            break;
          }
          case "schedule":
            await ctx.scheduler.runAfter(0, labelled, { id, label: `${label}s` });
            break;
          case "file":
            if (file !== undefined) await ctx.storage.delete(file);
            break;
          case "tried":
            await ctx.runMutation(labelled, { id, label: `${label}t` }).catch(() => null);
            break;
          case "keep":
            await history.create(ctx, id);
            break;
          case "caught":
            await history.create(ctx, id).catch(() => null);
            break;
          case "bad":
            await Reflect.apply(ctx.db.patch, ctx.db, ["notes", id, { n: "x" }]);
            break;
          case "badbody":
            await Reflect.apply(ctx.db.patch, ctx.db, ["notes", id, { body: 5 }]);
            break;
          case "trybad":
            for (const refused of [{ n: "x" }, { body: 5 }])
              try {
                await Reflect.apply(ctx.db.patch, ctx.db, ["notes", id, refused]);
              } catch {
                await ctx.db.patch("notes", id, { label: `${label}t` });
              }
            break;
          case "fit":
            await ctx.db.insert("notes", overfit(`${row.key}-fit`));
            break;
          case "tryfar": {
            const { _id, _creationTime, ...kept } = row;
            const refused = {
              r: () => Reflect.apply(ctx.db.replace, ctx.db, ["notes", id, { ...kept, n: "x" }]),
              b: () => Reflect.apply(ctx.db.replace, ctx.db, ["notes", id, { ...kept, body: 5 }]),
              c: () => ctx.runMutation(strided, { id, job, steps: ["bad"] }),
              d: () => ctx.runMutation(strided, { id, job, steps: ["badbody"] }),
              e: () => ctx.runMutation(strided, { id, job, steps: ["fit"] }),
              i: () => ctx.db.insert("notes", overfit(`${row.key}-fit`)),
              p: () => ctx.db.patch("notes", id, { blocks: OVERFIT }),
            };
            let caught = "";
            for (const [name, write] of Object.entries(refused))
              try {
                await write();
              } catch {
                caught += name;
              }
            await ctx.db.patch("notes", id, { label: `${label}${caught}` });
            break;
          }
          // Its record names a function scheduled and its run schedules none.
          case "owe":
          // Its record edits the held text and its run writes none of it.
          case "skip":
            break;
          default:
            throw new ConvexError(`oracle: ${step}`);
        }
      }
      return null;
    },
  }),
  span: replicated.mutation({
    args: { key: v.string(), a: v.id("notes"), b: v.id("notes"), ra: v.any(), rb: v.any() },
    handler: async (ctx, { key, a, b, ra, rb }) => {
      await ctx.db.insert("parents", { key, n: 0 });
      await ctx.db.patch("notes", a, { rich: ra });
      await ctx.db.patch("notes", b, { rich: rb });
      return null;
    },
  }),
  twain: replicated.mutation({
    args: { id: v.id("notes"), rich: v.any(), seen: v.string() },
    handler: async (ctx, { id, rich, seen }) => {
      const row = await ctx.db.get("notes", id);
      if (row === null) throw new ConvexError("oracle: no note");
      const holds = (text: string | undefined): number => (text?.includes(seen) === true ? 1 : 0);
      await ctx.db.patch("notes", id, {
        rich,
        n: holds(row.rich.text) + 2 * holds(row.gloss?.text),
      });
      return null;
    },
  }),
  press: replicated.mutation({
    args: { id: v.id("notes"), pos: v.number(), text: v.string() },
    handler: async (ctx, { id, pos, text }) => {
      const row = await ctx.db.get("notes", id);
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", id, {
        rich: { text: typed(row.rich.text, pos, text), marks: row.rich.marks },
      });
      return null;
    },
  }),
  beside: replicated.mutation({
    args: { id: v.id("notes"), pos: v.number(), text: v.string() },
    handler: async (ctx, { id, pos, text }) => {
      const row = await ctx.db.get("notes", id);
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", id, {
        rich: { text: typed(row.rich.text, pos, text), marks: row.rich.marks },
        gloss: row.gloss,
      });
      return null;
    },
  }),
  trim: replicated.mutation({
    args: { id: v.id("notes"), add: v.optional(v.string()), cut: v.optional(v.string()) },
    handler: async (ctx, { id, add, cut }) => {
      const row = await ctx.db.get("notes", id);
      if (row === null) throw new ConvexError("oracle: no note");
      const kept = (row.refs ?? []).map((item) =>
        cut === undefined ? item : { ...item, t: item.t.replace(cut, "") },
      );
      await ctx.db.patch("notes", id, { refs: add === undefined ? kept : [{ t: add }, ...kept] });
      return null;
    },
  }),
  pin: replicated.mutation({
    args: {
      id: v.id("notes"),
      key: v.string(),
      field: v.string(),
      value: v.any(),
      pick: v.string(),
    },
    handler: async (ctx, { id, key, field, value, pick }) => {
      await ctx.db.patch("notes", id, { [field === OUTLINE ? OUTLINE : REFS]: value });
      const items: unknown[] = Array.isArray(value) ? value : [];
      const item = Object(items.find((each) => Reflect.get(Object(each), "t") === pick));
      const spelled = (held: unknown): string => (typeof held === "string" ? held : "none");
      await ctx.db.insert("parents", {
        key,
        n: 0,
        pin: spelled(Reflect.get(item, "_id")),
        ref: spelled(Reflect.get(item, "ref")),
        under: spelled(Reflect.get(item, "parent")),
      });
      return null;
    },
  }),
  lay: replicated.mutation({
    args: { id: v.id("notes"), field: v.string(), value: v.any() },
    handler: async (ctx, { id, field, value }) => {
      await ctx.db.patch("notes", id, {
        [field === FOLIO ? FOLIO : field === OUTLINE ? OUTLINE : field === TASKS ? TASKS : REFS]:
          value,
      });
      return null;
    },
  }),
  keep: replicated.mutation({
    args: { id: v.id("notes"), n: v.number() },
    handler: async (ctx, { id, n }) => {
      const row = await ctx.db.get("notes", id);
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", id, {
        rich: mirrored(row.rich.text.slice(-n)),
        refs: (row.refs ?? []).slice(0, n),
      });
      return null;
    },
  }),
  save: replicated.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => (await history.create(ctx, id)).revId,
  }),
  restore: replicated.mutation({
    args: { id: v.id("notes"), revId: v.string() },
    handler: async (ctx, { id, revId }) => {
      await history.restore(ctx, id, revId);
      return null;
    },
  }),
  blind: replicated.mutation({
    args: { id: v.id("notes"), value: v.string(), props: v.any() },
    handler: async (ctx, { id, value, props }) => {
      await ctx.db.patch("notes", id, { body: value, props });
      return null;
    },
  }),
  parent: replicated.mutation({
    args: { key: v.string(), room: v.optional(v.number()), count: v.optional(v.number()) },
    handler: async (ctx, { key, room, count = 1 }) => {
      const id = await ctx.db.insert("parents", { key, n: 0 });
      for (let at = 1; at < count; at += 1) await ctx.db.insert("parents", { key, n: at });
      for (
        let at = 0;
        room !== undefined &&
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `spend${at}`))
          .first();
      return id;
    },
  }),
  /** docs/spec/fields/lineage.yaml, Inline: `parent` written as a parent and as a block, then
   * handed to a nested `child`, whose handed pairs keep the parent's. */
  aliased: replicated.mutation({
    args: { parent: v.id("parents"), key: v.string() },
    handler: async (ctx, { parent, key }) => {
      await ctx.db.patch("parents", parent, { up: parent });
      await ctx.db.patch("parents", parent, { alias: parent });
      await ctx.runMutation(childed, { parent, key });
      return null;
    },
  }),
  seat: replicated.mutation({
    args: { room: v.id("rooms"), user: v.string() },
    handler: async (ctx, { room, user }) => await ctx.db.insert("seats", { room, user }),
  }),
  den: replicated.mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("rooms", { kind: "shared" }),
  }),
  /** docs/spec/fields/sealed.yaml, Redacted: an argument sealed to the room beside it. */
  addressed: replicated.mutation({
    args: { room: v.id("rooms"), memo: e.sealed(v.string(), "room") },
    handler: async (ctx, { room, memo }) => await ctx.db.insert("tallies", { room, memo, n: 0 }),
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a plain memo on each of `tallies`, so the run roots
   * each tally's room. */
  memoed: replicated.mutation({
    args: { tallies: v.array(v.id("tallies")) },
    handler: async (ctx, { tallies }) => {
      for (const id of tallies)
        await ctx.db.patch("tallies", id, { memo: await ctx.open([], () => "plain") });
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: `memoed` nested, so its roots go with this run's,
   * then thrown on where `thrown`. */
  planted: replicated.mutation({
    args: { tallies: v.array(v.id("tallies")), thrown: v.optional(v.boolean()) },
    handler: async (ctx, { tallies, thrown }) => {
      await ctx.runMutation(memoed, { tallies });
      if (thrown === true) throw new ConvexError("planted");
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `fit` nested, after `other:touch` where
   * `target` is the parent's, so the module `fit` calls stands loaded before it. */
  outer: replicated.mutation({
    args: { room: v.number(), target: v.union(v.literal("parent"), v.literal("same")) },
    handler: async (ctx, args) => {
      if (args.target === "parent") await ctx.runMutation(touch, {});
      await ctx.runMutation(fit, args);
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: reads until `room` is left, then calls
   * `other:touch`, which its caller loaded, or `inner`, of its own module. */
  fit: replicated.mutation({
    args: { room: v.number(), target: v.union(v.literal("parent"), v.literal("same")) },
    handler: async (ctx, { room, target }) => {
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `fit${at}`))
          .first();
      await ctx.runMutation(target === "parent" ? touch : inner, {});
      return null;
    },
  }),
  inner: replicated.mutation({ args: {}, handler: async () => await Promise.resolve(null) }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: a nested query refused for its argument
   * before it starts, then reads until `room` is left and calls `inner`, the run's first call to
   * start. */
  refit: replicated.mutation({
    args: { room: v.number() },
    handler: async (ctx, { room }) => {
      await ctx.runQuery(padListed, { pad: "x".repeat(LIMITS.functionArgumentBytes) }).then(
        () => undefined,
        () => undefined,
      );
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `refit${at}`))
          .first();
      await ctx.runMutation(inner, {});
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `calls` nested calls over two modules,
   * or of `still` where `query`. */
  fan: replicated.mutation({
    args: { calls: v.number(), query: v.optional(v.boolean()) },
    handler: async (ctx, { calls, query }) => {
      for (let at = 0; at < calls; at += 1)
        if (query === true) await ctx.runQuery(still, {});
        else await ctx.runMutation(at % 2 === 0 ? inner : touch, {});
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `relay`, which calls `other:peek`, then
   * reads until `room` is left and calls `other:peek`, its module loaded beneath `relay`. */
  chained: replicated.mutation({
    args: { room: v.number() },
    handler: async (ctx, { room }) => {
      await ctx.runQuery(relay, {});
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `chained${at}`))
          .first();
      await ctx.runQuery(peek, {});
      return null;
    },
  }),
  relay: replicated.query({
    args: {},
    handler: async (ctx) => {
      await ctx.runQuery(peek, {});
      return null;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `other:peek` and `still` started
   * together, the run's first calls, then reads until `room` is left and calls `other:peek`. */
  paired: replicated.query({
    args: { room: v.number() },
    handler: async (ctx, { room }) => {
      await Promise.all([ctx.runQuery(peek, {}), ctx.runQuery(still, {})]);
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `paired${at}`))
          .first();
      await ctx.runQuery(peek, {});
      return null;
    },
  }),
  still: replicated.query({ args: {}, handler: async () => await Promise.resolve(null) }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `still` started, reads until `room` is
   * left, then two calls of `other:peek` started `gap` microtasks apart, each caught: how many
   * applied. */
  crowded: replicated.query({
    args: { room: v.number(), gap: v.number() },
    handler: async (ctx, { room, gap }) => {
      await ctx.runQuery(still, {});
      for (
        let at = 0;
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > room;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `crowded${at}`))
          .first();
      const applied = async () =>
        await ctx.runQuery(peek, {}).then(
          () => 1,
          (error: unknown) => {
            if (limits(error) === "limitExceeded") return 0;
            throw error;
          },
        );
      const first = applied();
      for (let turn = 0; turn < gap; turn += 1) await Promise.resolve();
      const [one, two] = await Promise.all([first, applied()]);
      return one + two;
    },
  }),
  /** docs/spec/runtime/limits/transactions.yaml, Guarded: `calls` calls of `other:peek` started
   * together. */
  swarm: replicated.query({
    args: { calls: v.number() },
    handler: async (ctx, { calls }) => {
      await Promise.all(Array.from({ length: calls }, async () => await ctx.runQuery(peek, {})));
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: each of `tallies`'s memo cleared. */
  unmemoed: replicated.mutation({
    args: { tallies: v.array(v.id("tallies")) },
    handler: async (ctx, { tallies }) => {
      for (const id of tallies) await ctx.db.patch("tallies", id, { memo: undefined });
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a plain memo on each of `tallies`, then `unmemoed`
   * nested, so the run commits no plain memo and roots no room. */
  replanted: replicated.mutation({
    args: { tallies: v.array(v.id("tallies")) },
    handler: async (ctx, { tallies }) => {
      for (const id of tallies)
        await ctx.db.patch("tallies", id, { memo: await ctx.open([], () => "plain") });
      await ctx.runMutation(unmemoed, { tallies });
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a replace of `tally` its schema refuses, caught. */
  refailed: replicated.mutation({
    args: { tally: v.id("tallies") },
    handler: async (ctx, { tally }) => {
      await unroomed(ctx, tally);
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a shared room this run inserts, a caught replace with
   * a plain memo in it of a tally this run deleted, then the room deleted: the run commits. */
  phantom: replicated.mutation({
    args: {},
    handler: async (ctx) => {
      const room = await ctx.db.insert("rooms", { kind: "shared" });
      const tally = await ctx.db.insert("tallies", { room, n: 0 });
      await ctx.db.delete("tallies", tally);
      const replace: unknown = Reflect.get(ctx.db, "replace");
      if (typeof replace !== "function") throw new ConvexError({ code: "unreplaceable" });
      const taken = await Promise.resolve(
        Reflect.apply(replace, ctx.db, ["tallies", tally, { room, memo: "plain", n: 0 }]),
      ).then(
        () => true,
        () => false,
      );
      if (taken) throw new ConvexError({ code: "replaced" });
      await ctx.db.delete("rooms", room);
      return null;
    },
  }),
  /** docs/spec/runtime/limits/documents.yaml, Document: a patch of `tally` naming a field past
   * Convex's field name rules, which the run answers typed. */
  misnamed: replicated.mutation({
    args: {
      tally: v.id("tallies"),
      kind: v.union(v.literal("long"), v.literal("dollar"), v.literal("ascii")),
    },
    handler: async (ctx, { tally, kind }) => {
      const name = { long: "k".repeat(1025), dollar: "$bad", ascii: "\u00e9" }[kind];
      await ctx.db.patch("tallies", tally, { [name]: 1 });
      return null;
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: patches of `tally` the run does not await, one of a
   * row it deleted between them, then a read: the read sees the writes in the order they were
   * called, and the patch of the deleted row rejects. */
  unawaited: replicated.mutation({
    args: { tally: v.id("tallies") },
    handler: async (ctx, { tally }) => {
      const held = await ctx.db.get("tallies", tally);
      if (held === null) return null;
      const gone = await ctx.db.insert("tallies", { room: held.room, n: 0 });
      await ctx.db.delete("tallies", gone);
      void ctx.db.patch("tallies", tally, { n: 1 });
      const failed = ctx.db.patch("tallies", gone, { n: 9 }).then(
        () => "applied",
        () => "rejected",
      );
      void ctx.db.patch("tallies", tally, { n: 2 });
      const read = await ctx.db.get("tallies", tally);
      return [read?.n ?? null, await failed];
    },
  }),
  /** docs/spec/mutations/nested.yaml, Serial: a patch of `tally` whose field getter throws an
   * error whose message getter throws, then a proxy whose prototype read throws; the run catches
   * the very value each getter threw. */
  misgot: replicated.mutation({
    args: { tally: v.id("tallies") },
    handler: async (ctx, { tally }) => {
      const thrown = new Error("getter");
      Object.defineProperty(thrown, "message", {
        get(): string {
          throw new ConvexError({ code: "message read" });
        },
      });
      const proxied = new Proxy(
        {},
        {
          getPrototypeOf(): object | null {
            throw new ConvexError({ code: "prototype read" });
          },
        },
      );
      for (const each of [thrown, proxied]) {
        const value = {
          get n(): number {
            throw each;
          },
        };
        const caught: unknown = await ctx.db.patch("tallies", tally, value).then(
          () => undefined,
          (error: unknown) => error,
        );
        if (caught !== each) return false;
      }
      return true;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a plain memo on `tally`, then `refailed` run nested
   * where `nested`, else in this run, so a check the failed replace never wrote still stands. */
  recaught: replicated.mutation({
    args: { tally: v.id("tallies"), nested: v.boolean() },
    handler: async (ctx, { tally, nested }) => {
      await ctx.db.patch("tallies", tally, { memo: await ctx.open([], () => "plain") });
      if (nested) await ctx.runMutation(refailed, { tally });
      else await unroomed(ctx, tally);
      return null;
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted; docs/spec/principles.yaml, NoLoss: a tally counting `n`
   * with a plain memo, into a room of `kind` this run inserts, its refusal caught: the code it was
   * refused with, else `taken`. */
  implanted: replicated.mutation({
    args: { kind: v.union(v.literal("shared"), v.literal("private")), n: v.number() },
    handler: async (ctx, { kind, n }): Promise<string> => {
      const room = await ctx.db.insert("rooms", { kind });
      const memo = await ctx.open([], () => "plain");
      return await ctx.db.insert("tallies", { room, memo, n }).then(
        () => "taken",
        (error: unknown) =>
          error instanceof ConvexError ? String(record(error.data)?.["code"]) : String(error),
      );
    },
  }),
  /** docs/spec/fields/sealed.yaml, Rooted: a plain memo on `tally`, whose room no root names, then
   * a move of it to a keyless room this run inserts. */
  rehoused: replicated.mutation({
    args: { tally: v.id("tallies") },
    handler: async (ctx, { tally }) => {
      await ctx.db.patch("tallies", tally, { memo: await ctx.open([], () => "plain") });
      const room = await ctx.db.insert("rooms", { kind: "shared" });
      await ctx.db.patch("tallies", tally, { room });
      return null;
    },
  }),
  /** docs/spec/principles.yaml, NoLoss: a write of `id`'s text and count, then one of both `how`
   * says that Convex refuses for its creation time, caught: whether it was refused. */
  relapsed: replicated.mutation({
    args: { id: v.id("notes"), how: v.union(v.literal("patch"), v.literal("replace")) },
    handler: async (ctx, { id, how }) => {
      await ctx.db.patch("notes", id, { body: "good", n: 1 });
      const held = await ctx.db.get("notes", id);
      if (held === null) return false;
      const bad = { body: "bad", n: 2, _creationTime: 1 };
      const written =
        how === "patch"
          ? ctx.db.patch("notes", id, bad)
          : ctx.db.replace("notes", id, { ...held, ...bad });
      return await written.then(
        () => false,
        () => true,
      );
    },
  }),
  /** docs/spec/fields/log.yaml, Removed: a namesake inserted, or one replaced, without the text
   * `toString`, the code it was refused with, else `taken`; or, `optional`, one replaced without
   * the text `valueOf`: whether the row still holds it. */
  misheld: replicated.mutation({
    args: { how: v.union(v.literal("insert"), v.literal("replace"), v.literal("optional")) },
    handler: async (ctx, { how }): Promise<string> => {
      const write = (method: string, ...args: unknown[]): Promise<unknown> => {
        const run: unknown = Reflect.get(ctx.db, method);
        if (typeof run !== "function") throw new ConvexError({ code: "unwritable" });
        return Promise.resolve(Reflect.apply(run, ctx.db, ["namesakes", ...args]));
      };
      const refused = (error: unknown): string =>
        error instanceof ConvexError ? String(record(error.data)?.["code"]) : String(error);
      if (how === "insert") return await write("insert", { n: 1 }).then(() => "taken", refused);
      const id = await write("insert", { n: 1, toString: "a", valueOf: "b" });
      if (how === "replace")
        return await write("replace", id, { n: 2 }).then(() => "taken", refused);
      await write("replace", id, { n: 2, toString: "c" });
      const left = record(await ctx.db.query("namesakes").order("desc").first());
      return left !== undefined && Object.hasOwn(left, "valueOf") ? "kept" : "removed";
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count, read by the call `tally` nests, past
   * `probes` of its absent fields. */
  tallied: replicated.mutation({
    args: { id: v.id("tallies"), probes: v.optional(v.number()), lazy: lazyValidator },
    handler: async (ctx, { id, probes, lazy }) => {
      const tally = await ctx.db.get("tallies", id);
      for (let at = 0; at < (probes ?? 0); at += 1) Reflect.get(tally ?? {}, `p${at}`);
      return handedCount(lazy, () => tally?.n ?? 0);
    },
  }),
  /** docs/spec/sync/peers.yaml, Joined: `lodged`'s write, answering the tally's id. */
  lodged: replicated.mutation({
    args: lodging,
    handler: async (ctx, { room, id, n }) => {
      if (id === undefined) return await ctx.db.insert("tallies", { room, n });
      await ctx.db.patch("tallies", id, { n });
      return id;
    },
  }),
  /** docs/spec/sync/peers.yaml, Joined: a write of `caught`, then thrown, so it commits nothing. */
  unlodged: replicated.mutation({
    args: lodging,
    handler: async (ctx, { room, id, n }) => {
      if (id === undefined) await ctx.db.insert("tallies", { room, n, caught: n });
      else await ctx.db.patch("tallies", id, { caught: n });
      throw new ConvexError("unlodged");
    },
  }),
  /** docs/spec/sync/peers.yaml, Joined: `lodged`'s write in each of `steps`, by this run, a nested
   * call, a nested call it catches, or a patch of `caught` Convex refuses, caught, the first
   * inserting where `id` is absent. */
  lodge: replicated.mutation({
    args: {
      ...lodging,
      steps: v.array(
        v.union(v.literal("own"), v.literal("nested"), v.literal("caught"), v.literal("refused")),
      ),
    },
    handler: async (ctx, { room, id, n, steps }) => {
      let target = id;
      for (const [at, step] of steps.entries()) {
        const write = { room, n: n + at, ...(target === undefined ? {} : { id: target }) };
        if (step === "nested") target = await ctx.runMutation(lodged, write);
        else if (step === "caught") await ctx.runMutation(unlodged, write).catch(() => null);
        else if (step === "refused" && target !== undefined)
          await ctx.db
            .patch("tallies", target, { caught: write.n, _creationTime: 1 })
            .catch(() => null);
        else if (target === undefined)
          target = await ctx.db.insert("tallies", { room, n: write.n });
        else await ctx.db.patch("tallies", target, { n: write.n });
      }
      return null;
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count written one past what `tallied` read. */
  tally: replicated.mutation({
    args: { id: v.id("tallies"), probes: v.optional(v.number()), lazy: lazyValidator },
    handler: async (ctx, { id, probes, lazy }) => {
      const got = await ctx.runMutation(tallied, {
        id,
        ...(probes === undefined ? {} : { probes }),
        ...(lazy === undefined ? {} : { lazy }),
      });
      await ctx.db.patch("tallies", id, { n: handedOne(got) });
      return null;
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count, read by the call `retally` nests
   * past `probes` of its absent fields, and thrown on. */
  untallied: replicated.mutation({
    args: { id: v.id("tallies"), thrown: thrownValidator, probes: v.optional(v.number()) },
    handler: async (ctx, { id, thrown, probes }) => {
      const tally = await ctx.db.get("tallies", id);
      for (let at = 0; at < (probes ?? 0); at += 1) Reflect.get(tally ?? {}, `p${at}`);
      if (thrown === "read")
        return await Promise.reject({
          [Symbol.for("ConvexError")]: true,
          get data(): { n: number } {
            return { n: tally?.n ?? 0 };
          },
        });
      return (tally?.n ?? 0) > 0 ? throwing(thrown) : null;
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count written past the throw of the call
   * that read it, which `retally` catches as plain Convex's caller does (`expect`). */
  retally: replicated.mutation({
    args: {
      id: v.id("tallies"),
      thrown: thrownValidator,
      probes: v.optional(v.number()),
      expect: v.string(),
    },
    handler: async (ctx, { id, thrown, probes, expect }) => {
      const caught = spelled(
        await ctx
          .runMutation(untallied, probes === undefined ? { id, thrown } : { id, thrown, probes })
          .then(
            () => undefined,
            (error: unknown) => error,
          ),
      );
      if (caught !== expect)
        throw new ConvexError(`retally caught ${caught} where plain Convex catches ${expect}`);
      await ctx.db.patch("tallies", id, { n: 7 });
      return null;
    },
  }),
  /** docs/spec/errors/codes.yaml, Forged: a throw, nested by `spelt`. */
  unspelt: replicated.query({
    args: { thrown: thrownValidator },
    handler: async (ctx, { thrown }) =>
      await (thrown === "reworded"
        ? rewording(ctx.runQuery(echoedRef, { key: "x".repeat(LIMITS.functionArgumentBytes) }))
        : throwing(thrown)),
  }),
  /** docs/spec/errors/codes.yaml, Forged: what a query catches of its nested `unspelt`'s throw,
   * as plain Convex's `spelt` catches it. */
  spelt: replicated.query({
    args: { thrown: thrownValidator },
    handler: async (ctx, { thrown }) =>
      spelled(
        await ctx.runQuery(unspelt, { thrown }).then(
          () => undefined,
          (error: unknown) => error,
        ),
      ),
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count, read by the query `recount` nests,
   * answered or thrown on. */
  counted: replicated.query({
    args: {
      id: v.id("tallies"),
      thrown: v.optional(v.boolean()),
      lazy: lazyValidator,
      brim: v.optional(v.number()),
      heavy: v.optional(v.array(v.id("notes"))),
      pad: v.optional(v.string()),
      polls: v.optional(v.number()),
    },
    handler: async (ctx, { id, thrown, lazy, brim, heavy, polls }) => {
      const tally = await ctx.db.get("tallies", id);
      for (const row of heavy ?? []) await ctx.db.get(row);
      for (let at = 0; at < (polls ?? 0); at += 1) await ctx.meta.getTransactionMetrics();
      if (thrown === true && (tally?.n ?? 0) >= 0) throw new ConvexError("counted over");
      if (brim !== undefined && (tally?.n ?? 0) >= 0) return "x".repeat(brim);
      return handedCount(lazy, () => tally?.n ?? 0);
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count read and nothing returned, as its
   * `returns: v.null()` declares. */
  noted: replicated.query({
    args: { id: v.id("tallies") },
    returns: v.null(),
    handler: async (ctx, { id }) => {
      Reflect.get((await ctx.db.get("tallies", id)) ?? {}, "n");
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's count written one past what the query it
   * nests read, answered, thrown or refused past the return limit (`brim`), and caught. */
  recount: replicated.mutation({
    args: {
      id: v.id("tallies"),
      thrown: v.optional(v.boolean()),
      lazy: lazyValidator,
      none: v.optional(v.boolean()),
      brim: v.optional(v.number()),
      heavy: v.optional(v.array(v.id("notes"))),
      padding: v.optional(v.number()),
      polls: v.optional(v.number()),
    },
    handler: async (ctx, { id, thrown, lazy, none, brim, heavy, padding, polls }) => {
      const got =
        none === true
          ? await ctx.runQuery(noted, { id })
          : thrown === true || brim !== undefined
            ? await ctx
                .runQuery(counted, {
                  id,
                  ...(brim === undefined ? { thrown } : { brim }),
                  ...(heavy === undefined ? {} : { heavy }),
                  ...(padding === undefined ? {} : { pad: "x".repeat(padding) }),
                  ...(polls === undefined ? {} : { polls }),
                })
                .catch(() => 0)
            : await ctx.runQuery(counted, { id, ...(lazy === undefined ? {} : { lazy }) });
      await ctx.db.patch("tallies", id, { n: handedOne(got) });
      return null;
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's `then` written one past what it read. */
  thenned: replicated.mutation({
    args: { id: v.id("tallies") },
    handler: async (ctx, { id }) => {
      const tally = await ctx.db.get("tallies", id);
      const then = tally !== null && "then" in tally ? (tally.then ?? 0) : 0;
      // oxlint-disable-next-line unicorn/no-thenable -- docs/spec/sync/peers.yaml, Superseded: a field named `then` reads as any other
      await ctx.db.patch("tallies", id, { then: then + 1 });
      return null;
    },
  }),
  /** docs/spec/sync/peers.yaml, Superseded: a tally's `then` overwritten blind. */
  told: replicated.mutation({
    args: { id: v.id("tallies") },
    handler: async (ctx, { id }) => {
      const first = await ctx.db.query("tallies").first();
      let iterated = 0;
      for await (const tally of ctx.db.query("tallies")) if (tally._id === id) iterated += 1;
      if ((await ctx.db.get("tallies", id)) !== null && first !== null && iterated === 1)
        // oxlint-disable-next-line unicorn/no-thenable -- docs/spec/sync/peers.yaml, Superseded: a field named `then` reads as any other
        await ctx.db.patch("tallies", id, { then: 7 });
      return null;
    },
  }),
  rank: replicated.mutation({
    args: { key: v.string(), n: v.number() },
    handler: async (ctx, { key, n }) => {
      const row = await ctx.db
        .query("parents")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no parent");
      await ctx.db.patch("parents", row._id, { n });
      return null;
    },
  }),
  child: replicated.mutation({
    args: { parent: v.id("parents"), key: v.string() },
    handler: async (ctx, { parent, key }) => {
      const held = await ctx.db.get("parents", parent);
      if (held === null) throw new ConvexError("oracle: no parent");
      await ctx.db.insert("notes", { key, ...FIRST, n: held.n });
      return null;
    },
  }),
  skim: replicated.mutation({
    args: { key: v.string(), value: v.string(), write: v.boolean() },
    handler: async (ctx, { key, value, write }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      if (write) await ctx.db.patch("notes", row._id, { body: value });
      for (
        let at = 0;
        at < LIMITS.indexRanges &&
        (await ctx.meta.getTransactionMetrics()).databaseQueries.remaining > 0;
        at += 1
      )
        await ctx.db
          .query("notes")
          .withIndex("by_key", (q) => q.eq("key", `skim${at}`))
          .first();
      return null;
    },
  }),
  note: replicated.mutation({
    args: { key: v.string(), value: v.optional(v.string()), insert: v.optional(v.boolean()) },
    handler: async (ctx, { key, value, insert }) => {
      if (insert === true) {
        await ctx.db.insert("notes", { key, ...FIRST, note: value });
        return null;
      }
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.patch("notes", row._id, { note: value });
      return null;
    },
  }),
  block: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      await ctx.db.insert("blocks", { key, order: [] });
      return null;
    },
  }),
  split: replicated.mutation({
    args: {
      key: v.string(),
      into: v.string(),
      after: v.optional(v.string()),
      placed: v.optional(v.id("blocks")),
    },
    handler: async (ctx, { key, into, after, placed }) => {
      const block = async (named: string) => {
        const row = await ctx.db
          .query("blocks")
          .withIndex("by_key", (q) => q.eq("key", named))
          .unique();
        if (row === null) throw new ConvexError("oracle: no block");
        return row;
      };
      const row = await block(into);
      const created = await ctx.db.insert("blocks", { key, order: [] });
      const at =
        placed !== undefined
          ? row.order.indexOf(placed)
          : after === undefined
            ? -1
            : row.order.indexOf((await block(after))._id);
      const order = [...row.order];
      order.splice(at === -1 ? order.length : at + 1, 0, created);
      await ctx.db.patch("blocks", row._id, { order });
      return null;
    },
  }),
  join: replicated.mutation({
    args: { key: v.string(), into: v.string() },
    handler: async (ctx, { key, into }) => {
      const block = async (named: string) => {
        const row = await ctx.db
          .query("blocks")
          .withIndex("by_key", (q) => q.eq("key", named))
          .unique();
        if (row === null) throw new ConvexError("oracle: no block");
        return row;
      };
      const row = await block(into);
      const joined = (await block(key))._id;
      await ctx.db.patch("blocks", row._id, { order: row.order.filter((id) => id !== joined) });
      return null;
    },
  }),
  link: replicated.mutation({
    args: { key: v.string(), into: v.string(), anew: v.optional(v.boolean()) },
    handler: async (ctx, { key, into, anew }) => {
      const row = await ctx.db
        .query("blocks")
        .withIndex("by_key", (q) => q.eq("key", into))
        .unique();
      if (row === null) throw new ConvexError("oracle: no block");
      const created = await ctx.db.insert("blocks", { key, order: [] });
      const cells = (row.cells ?? []).map((cell, at) =>
        at !== 0 ? cell : anew === true ? { ref: created } : { ...cell, ref: created },
      );
      await ctx.db.patch("blocks", row._id, { cells });
      return null;
    },
  }),
  relink: replicated.mutation({
    args: { into: v.string(), to: v.string(), add: v.optional(v.string()) },
    handler: async (ctx, { into, to, add }) => {
      const block = async (named: string) => {
        const row = await ctx.db
          .query("blocks")
          .withIndex("by_key", (q) => q.eq("key", named))
          .unique();
        if (row === null) throw new ConvexError("oracle: no block");
        return row;
      };
      const row = await block(into);
      const ref = (await block(to))._id;
      const cells = (row.cells ?? []).map((cell, at) => (at === 0 ? { ...cell, ref } : cell));
      if (cells.length === 0) cells.push({ ref });
      if (add !== undefined) cells.push({ ref: (await block(add))._id });
      await ctx.db.patch("blocks", row._id, { cells });
      return null;
    },
  }),
  put: replicated.mutation({
    args: { id: v.id("notes"), field: v.string(), value: v.any() },
    handler: async (ctx, { id, field, value }) => {
      await ctx.db.patch("notes", id, { [column(field)]: value });
      return null;
    },
  }),
  remove: replicated.mutation({
    args: { key: v.string() },
    handler: async (ctx, { key }) => {
      const row = await ctx.db
        .query("notes")
        .withIndex("by_key", (q) => q.eq("key", key))
        .unique();
      if (row === null) throw new ConvexError("oracle: no note");
      await ctx.db.delete("notes", row._id);
      return null;
    },
  }),
};

export class App {
  static readonly SCHEMA = schema;
  static readonly TABLE = "notes";
  static readonly NUMBER = 10_101;
  /** The table of the `split` shape, whose held `order` lists its rows by id. */
  static readonly BLOCKS = "blocks";
  static readonly BLOCKS_NUMBER = 10_102;
  /** The table of the `child` shape, which no collaborative field names. */
  static readonly PARENTS = "parents";
  static readonly PARENTS_NUMBER = 10_103;
  static readonly ROOMS = "rooms";
  static readonly ROOMS_NUMBER = 10_104;
  static readonly SEATS = "seats";
  static readonly SEATS_NUMBER = 10_105;
  /** The table of the `tally` shape, a plain count in a room's audience. */
  static readonly TALLIES = "tallies";
  static readonly TALLIES_NUMBER = 10_106;
  static readonly PUSH = "embedded:push";
  /** The module of plain Convex's controls of `notes:echoed` and `notes:echo`. */
  static readonly PLAIN = "plain";
  /** The keyrings module's append, which a device's direct appends call. */
  static readonly APPEND = "_embedded/keyrings:append";
  /** The module's write endpoints, one a public mutation, which a push sends its record to
   * (docs/spec/mutations/replay.yaml, Transport). */
  static readonly WRITE = `${Transport.WRITES}/${MODULE}`;
  /** The writer's asked questions, `_embedded/writer:ask`. */
  static readonly ASK = "_embedded/writer:ask";

  /** Each held field's kind as the engine reads it. */
  readonly kinds: ReadonlyMap<Viewable, Kind>;
  /** The kind of the `blocks` table's held `order`. */
  readonly order: Kind;
  /** The kind of the `blocks` table's held `cells`. */
  readonly cells: Kind;
  /** The table's indexes, as the store orders them. */
  readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>;
  readonly installation = new Installation({
    component,
    manifest: { notes: manifest.notes },
    schema: new Computed(schema),
  });
  readonly #settle = new Settle({ component, analysis: encodeAnalysis(schema.analysis) });

  constructor() {
    const kinds = this.installation.kinds.get(App.TABLE);
    const viewed: readonly Viewable[] = [
      ...HELDS,
      NOTE,
      ...TEXTS,
      GRID,
      TASKS,
      "gloss",
      ...GLOSSES,
    ];
    this.kinds = new Map(
      viewed.map((name): [Viewable, Kind] => {
        const kind = kinds?.get(name);
        if (kind === undefined) throw new EmbeddedInvariantError(`oracle app: no kind ${name}`);
        return [name, kind];
      }),
    );
    const order = this.installation.kinds.get(App.BLOCKS)?.get("order");
    if (order === undefined) throw new EmbeddedInvariantError("oracle app: no kind order");
    this.order = order;
    const cells = this.installation.kinds.get(App.BLOCKS)?.get("cells");
    if (cells === undefined) throw new EmbeddedInvariantError("oracle app: no kind cells");
    this.cells = cells;
    this.indexes = new Map(
      [App.TABLE, App.BLOCKS, App.PARENTS].map((table) => [
        table,
        new Map(this.installation.indexes.get(table) ?? []),
      ]),
    );
  }

  /** Every function of the application into `registry`, under the names Convex gives them. */
  register(registry: Registry): void {
    registry.add(App.PUSH, embedded.push);
    const pulls = new Pull(component);
    for (const [kind, name] of Object.entries(Registry.PULLS))
      registry.add(name, Reflect.get(pulls, kind));
    registry.add(App.APPEND, new Keyrings(component).append);
    for (const [name, registration] of Object.entries(notes))
      registry.add(`${MODULE}:${name}`, registration);
    for (const [name, registration] of Object.entries(plain))
      registry.add(`${App.PLAIN}:${name}`, registration);
    registry.add("unloaded:unvalidated", unloaded.unvalidated);
    const moduleTransports = new Transports(notes, MODULE);
    const transports = moduleTransports.register(NAMES);
    for (const [name, registration] of Object.entries(transports))
      registry.add(`${Transport.MODULE}/${MODULE}:${name}`, registration);
    const written = moduleTransports.writes(
      NAMES.filter(
        (name) =>
          manifest.notes[name].kind === "mutation" && manifest.notes[name].visibility === "public",
      ),
    );
    for (const [name, registration] of Object.entries(written))
      registry.add(`${App.WRITE}:${name}`, registration);
    registry.add(
      App.ASK,
      new Writers({ component, analysis: encodeAnalysis(schema.analysis) }).ask,
    );
    registry.add("other:touch", other.touch);
    registry.add("other:peek", other.peek);
    for (const [name, registration] of Object.entries(
      new Transports(other, "other").register(["touch", "peek"]),
    ))
      registry.add(`${Transport.MODULE}/other:${name}`, registration);
    const reads = moduleTransports.reads(
      NAMES.filter((name) => manifest.notes[name].kind === "query"),
    );
    for (const [name, registration] of Object.entries(reads))
      registry.add(`${Transport.READS}/${MODULE}:${name}`, registration);
    const settle = this.#settle;
    const settled: Record<string, unknown> = {
      rows: settle.rows,
      remint: settle.remint,
      loads: settle.loads,
    };
    for (const [name, registration] of Object.entries(settled))
      registry.add(`${Transport.MODULE}/_settle:${name}`, registration);
  }
}

/** A held field as a device sends it, its container rows not yet paged. */
export type Keyed = Omit<HeldField, "rows"> & {
  readonly rows: { address: string[]; row: ArrayBuffer }[];
};

/** `system.ts`'s and `growth.ts`'s application: one replicated `notes` table holding `fields`,
 * written by `write` of its `body` as a history's handler does (docs/spec/fields/log.yaml,
 * Prepared: its argument, its argument and a write of its own, or nothing, else refused), read by
 * `read`, and by `wide`, which writes nothing. */
export class Sheet {
  readonly #installation;
  readonly #analysis;
  readonly #mutations;

  constructor(fields: Record<string, GenericValidator>) {
    const schema = defineEmbeddedSchema({ notes: replicatedTable(fields) });
    this.#analysis = encodeAnalysis(schema.analysis);
    this.#installation = new Installation({ component, schema: new Computed(schema) });
    const { mutation } = new Module<typeof schema>({
      component,
      analysis: this.#analysis,
    }).replicated;
    /** docs/spec/fields/base.yaml, Declared: a device names a text's `value` only declared so. */
    const value = fields["body"]?.kind === "string" ? e.text() : v.any();
    this.#mutations = {
      write: mutation({
        args: {
          id: v.id("notes"),
          value,
          how: v.union(v.literal("as"), v.literal("more"), v.literal("kept"), v.literal("refused")),
          more: v.optional(v.any()),
        },
        handler: async (ctx, { id, value, how, more }) => {
          if (how === "refused") throw new ConvexError("oracle: the handler refuses the write");
          if (how === "kept") await ctx.db.get("notes", id);
          else await ctx.db.patch("notes", id, { body: how === "more" ? more : value });
          return null;
        },
      }),
      read: mutation({
        args: { id: v.id("notes") },
        handler: async (ctx, { id }) => (await ctx.db.get("notes", id))?.["body"] ?? null,
      }),
      wide: mutation({ args: {}, handler: async () => await Promise.resolve(null) }),
    };
  }

  /** The field a history of `kind` writes, a map's keys the first `keys` a history draws. */
  static body(this: void, kind: Drawn, keys = 4): GenericValidator {
    const plain = Object.fromEntries(
      Array.from({ length: keys }, (_, at) => [Tokens.key(at), v.optional(v.string())]),
    );
    const list = e.list(v.object({ k: v.string(), v: v.number() }));
    const tree = e.tree(v.object({ k: v.string(), v: v.number(), n: e.count() }));
    switch (kind) {
      case "text":
        return e.text();
      case "list":
        return list;
      case "tree":
        return tree;
      case "map":
        return e.object(v.object(plain));
      case "object":
        return e.object(
          v.object({
            ...plain,
            title: v.optional(e.text()),
            items: v.optional(list),
            nodes: v.optional(tree),
            meta: v.optional(e.object(v.object({ ...plain, note: v.optional(e.text()) }))),
          }),
        );
    }
  }

  /** The kind of the held field `name`, as the deployment's installation reads it. */
  kind(name: string): Kind {
    const kind = this.#installation.kinds.get(App.TABLE)?.get(name);
    if (kind === undefined) throw new EmbeddedInvariantError(`oracle sheet: no kind ${name}`);
    return kind;
  }

  register(registry: Registry): void {
    const pulls = new Pull(component);
    for (const [kind, name] of Object.entries(Registry.PULLS))
      registry.add(name, Reflect.get(pulls, kind));
    const analysis = this.#analysis;
    registry.add(App.ASK, new Writers({ component, analysis }).ask);
    for (const [name, registration] of Object.entries(this.#mutations))
      registry.add(`${MODULE}:${name}`, registration);
    for (const [name, registration] of Object.entries(
      new Transports(this.#mutations, MODULE).writes(["write", "read", "wide"]),
    ))
      registry.add(`${App.WRITE}:${name}`, registration);
    const settle = new Settle({ component, analysis });
    for (const [name, registration] of Object.entries({
      rows: settle.rows,
      remint: settle.remint,
      loads: settle.loads,
    }))
      registry.add(`${Transport.MODULE}/_settle:${name}`, registration);
  }

  /** The seed a record of `replica` at `counter` is sent under. */
  static seed(this: void, replica: string, counter: number): string {
    return `${replica}:${counter}`;
  }

  /** A write endpoint's arguments for `replica`'s record at `counter`, as a signed-out device sends
   * them (docs/spec/sync/push.yaml, Batch): its held fields and its mutation's own `args`. */
  static sent(
    this: void,
    replica: string,
    counter: number,
    held: readonly Keyed[],
    args: Record<string, Value>,
  ): Record<string, unknown> {
    return {
      [Transport.WRITE]: {
        contract: CURRENT_WIRE_CONTRACT_ID,
        push: {
          kind: "own",
          standing: Sheet.standing(replica),
          record: {
            seed: Sheet.seed(replica, counter),
            counter,
            clock: counter,
            time: 1_700_000_000_000 + counter,
            held: Paged.encode(held.map((each) => ({ ...each, rows: Paged.encode(each.rows) }))),
          },
        },
      },
      [Transport.ARGS]: args,
    };
  }

  static standing(this: void, replica: string) {
    return {
      kind: "partition" as const,
      partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      replica,
    };
  }
}
