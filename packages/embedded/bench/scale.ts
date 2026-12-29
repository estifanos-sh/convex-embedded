// node --import ./packages/embedded/bench/scale/hook.ts packages/embedded/bench/scale.ts [options]
// (`run.ts --race gates --rows enterprise` runs it and reads its `gate` lines into the gates' table)
//
// The notes demo at enterprise scale: a private local backend (`tools/backend.ts`) holding the
// demo, seeded through the deployment's own functions as a signed-in user calls them, and Node
// devices on the addon (`bench/scale/device.ts`) that join, scroll, open, type and create the way
// the apps do. Each size axis runs at N and at 10N, so each operation's counted work a unit at
// both sizes says whether it grows (docs/engineering/shape.yaml, Gates: more than twofold at
// tenfold is red; each count a unit prints as a `gate` line). Every timed operation is reported as
// p50, p99 and worst; the backend's runs, documents read and written per operation come from its
// function log (`runner/functions.ts`). Reports land in
// `target/bench/scale/`. Never shipped.
//
//   --axes pages,blocks,history,spaces,devices   the axes to run (default all)
//   --pages 800,8000        pages in one space
//   --blocks 400,4000       blocks on one page: opened, scrolled 64 a page, edited remotely, typed,
//                           inserted at its end, pasted into; two devices inserting between the
//                           same two blocks at once
//   --history 1000,10000    edits of one block, its text held at one line, and a body of 64 KiB beside it
//   --spaces 10,100,1000    private spaces of one user, --fill pages each; at each size the deployment's
//                           page of spaces:list is red when refused or priced past its handler, its
//                           ranges a space reported
//   --fill 10               pages in each space of the spaces axis, at least one, sealed on the
//                           device that made it
//   --bulk                  seed all but the last --samples pages or blocks of an axis but spaces
//                           through the internal `samples:filled` or `samples:appended`, many to a
//                           transaction, rather than a create or insert a call
//   --devices 5,50          devices holding one space while another writes
//   --web 300,3000          pages in a space the web demo shows, scrolls and adds to
//   --absorb 4000           children of a block `blocks:merge` moves into its sibling, beside
//                           plain Convex's same walk (`plain:absorb`)
//   --pushed 100,1000       one-insert calls one writer makes one after another inside Convex's index
//                           retention: what its last pushes cost beyond its first
//   --shapes insert,edit    the shapes axis's rows by key (default every shape): a synthetic app's
//                           writes and reads on a device beside their plain twins (`SHAPES`)
//   --samples 50            creates, keystrokes and remote changes measured a size
//   --out target/bench/scale  where the report goes
import { spawn, type ChildProcess } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Backend } from "../../../tools/backend.ts";
import { signingKey } from "./benchkey.ts";
import { LogTail } from "./logtail.ts";
import { exec } from "./scale/exec.ts";
import { Lag } from "./scale/lag.ts";
import { marked } from "./scale/marked.ts";
import { Passkey, type Tokens } from "./scale/passkey.ts";
import type { Reached } from "./scale/plug.ts";
import { Functions, type Window } from "./runner/functions.ts";
import { PER } from "./runner/scale.ts";
import { PAGE } from "../../../demos/notes/lib/workspace.ts";
import { FIRST, MUTATIONS, PAGED, SCROLL, Web, type Pass } from "./scale/web.ts";
import { WIRE_SURFACE } from "../src/contract/generated.ts";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire.ts";
import { record, text } from "../src/lib/record.ts";
import { Bundle, Project } from "@estifanos-sh/convex-embedded/bundler";
import { Split } from "./scale/split.ts";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const CONVEX = join(ROOT, "node_modules/.bin/convex");
// An addon or pack compiler measured here is this tree's only where it lies in this tree, symlinks
// resolved: a path elsewhere can name another tree's build, which loads under this tree's contract
// whenever only the crates' insides differ. Each is handed on as that resolved path, so no search
// path finds another.
for (const name of ["CONVEX_EMBEDDED_NATIVE", "CONVEX_EMBEDDED_PACKER"]) {
  const path = process.env[name];
  if (path === undefined || path === "") continue;
  const found = realpathSync(resolve(path));
  const outside = relative(realpathSync(ROOT), found);
  if (outside === ".." || outside.startsWith(`..${sep}`) || isAbsolute(outside))
    throw new Error(`${name} names ${path}, outside ${ROOT}: build it in this tree`);
  process.env[name] = found;
}

/** The relying party the deployment takes when `RP_ID` and `RP_ORIGINS` are unset. */
const ORIGIN = "http://localhost:5173";
const USER = "scale";

const { values } = parseArgs({
  options: {
    axes: { type: "string", default: "pages,blocks,history,spaces,devices" },
    pages: { type: "string", default: "800,8000" },
    blocks: { type: "string", default: "400,4000" },
    history: { type: "string", default: "1000,10000" },
    spaces: { type: "string", default: "10,100,1000" },
    fill: { type: "string", default: "10" },
    bulk: { type: "boolean", default: false },
    devices: { type: "string", default: "5,50" },
    web: { type: "string", default: "300,3000" },
    absorb: { type: "string", default: "4000" },
    pushed: { type: "string", default: "100,1000" },
    samples: { type: "string", default: "50" },
    keep: { type: "boolean", default: false },
    out: { type: "string", default: "target/bench/scale" },
    hold: { type: "boolean", default: false },
    shapes: { type: "string" },
  },
});
const OUT = join(ROOT, values.out);
const sizes = (list: string): number[] => list.split(",").map(Number);
const axes = new Set(values.axes.split(","));
if (values.axes === "pages,blocks,history,spaces,devices")
  for (const axis of ["web", "absorb", "pushed"]) axes.add(axis);
const SIZES = {
  shapes: process.env.SHAPES ?? "1",
  heap: process.env.HEAP ?? "1000,10000",
  fresh: process.env.FRESH ?? "20",
  pages: values.pages,
  blocks: values.blocks,
  history: values.history,
  spaces: values.spaces,
  devices: values.devices,
  web: values.web,
  absorb: values.absorb,
  pushed: values.pushed,
};
// The axes this run answers for and how many sizes each runs at, which the gate runner reads
// (`bench/runner/scale.ts`).
console.log(
  `scale axes ${Object.entries(SIZES)
    .filter(([axis]) => axes.has(axis))
    .map(([axis, list]) => `${axis}:${new Set(sizes(list)).size}`)
    .join(",")}`,
);
// The demo's build copies the browser module from dist/wasm; without it the page's worker dies at
// boot and every wait in the page times out.
if (axes.has("web") && !existsSync(join(ROOT, "packages/embedded/dist/wasm/index.wasm")))
  throw new Error(
    "the web axis needs the browser module: run `node tools/build.ts wasm`, then remove demos/notes/web/dist",
  );
const SAMPLES = Number(values.samples);
/** `SPLIT=1`: the pages axis holds pages:list as `usePaginatedQuery` does, split when it grows. */
const SPLITTING = process.env.SPLIT === "1";

// ---- gates -----------------------------------------------------------------------------------

/** The least a red count grows by, so one more document is not red. */
const SLACK = 2;

/**
 * The run's `gate` lines (the gate runner reads them, `bench/runner/scale.ts`): each operation
 * measured at two or more sizes of an axis, each of its counts per operation at the smallest size
 * and at the largest, red where it grows more than twofold and by at least {@link SLACK}
 * (docs/engineering/shape.yaml, Gates); and one verdict for each counted operation, red where a row
 * of it was red or failed. An operation a size of which went unmeasured prints no green, so none
 * reads as fixed.
 */
const gates = (measured: readonly Row[]): object[] => {
  const lines: object[] = [];
  const failed = new Set(measured.flatMap((row) => (row.operation === "failed" ? [row.axis] : [])));
  const groups = new Map<string, Row[]>();
  for (const row of measured) {
    if (row.counted === undefined) continue;
    const key = `${row.axis}\u0000${row.operation}`;
    groups.set(key, [...(groups.get(key) ?? []), row]);
  }
  for (const group of groups.values()) {
    const [small, big] = [
      group.reduce((a, b) => (b.size < a.size ? b : a)),
      group.reduce((a, b) => (b.size > a.size ? b : a)),
    ];
    if (small.size === big.size) continue;
    for (const [counter, at] of Object.entries(small.counted ?? {})) {
      const atM = big.counted?.[counter];
      if (!PER.test(counter) || atM === undefined) continue;
      const pass =
        Number.isFinite(at) && Number.isFinite(atM) && (atM <= 2 * at || atM - at < SLACK);
      if (pass && failed.has(small.axis)) continue;
      lines.push({
        item: `${small.axis} ${small.operation}`,
        gate: counter,
        unit: "a unit",
        n: small.size,
        m: big.size,
        at: Number.isFinite(at) ? at : String(at),
        atM: Number.isFinite(atM) ? atM : String(atM),
        bound: `at most twice, or ${SLACK} more`,
        pass,
      });
    }
  }
  // Robel: a write or a rerun crosses into the Embedded component once, a call back into the
  // application counted as a crossing, and reads the caller's session no more than plain's run;
  // above is a bug (docs/spec/fields/log.yaml, Hold).
  const above = measured.filter(
    (row) =>
      row.axis === "crossings" &&
      ((row.counted?.embeddedMost ?? 0) > 1 || (row.counted?.sessionsPerRun ?? 0) > 1),
  );
  lines.push({
    gate: "one Embedded crossing a run",
    pass: above.length === 0,
    above: above.map(
      (row) =>
        `${row.operation} at ${row.size}: ${row.counted?.embeddedCallsPerRun} crossings and ${row.counted?.sessionsPerRun} session reads a run`,
    ),
  });
  // docs/spec/sync/push.yaml, Batch: a push answers every record it carries, so a device resends
  // none and pushes each create once.
  const pushes = new Map<number, { push: number; create: number }>();
  for (const row of measured.filter((each) => each.axis === "crossings")) {
    const runs = row.counted?.runs ?? 0;
    const held = pushes.get(row.size) ?? { push: 0, create: 0 };
    if (row.operation === "embedded:push") held.push = runs;
    if (row.operation === "pages:create") held.create = runs;
    pushes.set(row.size, held);
  }
  const resent = [...pushes].filter(([, { push, create }]) => create > 0 && push > create);
  lines.push({
    gate: "each create pushed once",
    pass: resent.length === 0,
    above: resent.map(
      ([size, { push, create }]) => `${push} pushes for ${create} creates at ${size}`,
    ),
  });
  const unsampled = measured.filter((row) => row.unsampled !== undefined);
  lines.push({
    gate: "every counted row sampled a unit",
    pass: unsampled.length === 0,
    above: unsampled.map((row) => `${row.axis} ${row.operation} at ${row.size}: ${row.unsampled}`),
  });
  // Each operation's rows are one verdict gate.
  const operations = new Map<string, Row[]>();
  for (const row of measured) {
    const gate = `${row.axis} ${row.operation}`;
    operations.set(gate, [...(operations.get(gate) ?? []), row]);
  }
  for (const [gate, judged] of operations) {
    const red = judged.filter((row) => row.red !== undefined);
    const whole = judged.every(
      (row) => row.counted !== undefined && row.unsampled === undefined && !failed.has(row.axis),
    );
    if (red.length === 0 && !whole) continue;
    lines.push({
      gate,
      pass: red.length === 0,
      red: red.map((row) => `${row.size}: ${row.red}`),
    });
  }
  return lines;
};

// ---- numbers ---------------------------------------------------------------------------------

interface Spread {
  n: number;
  p50: number;
  p99: number;
  max: number;
}

const spread = (samples: readonly number[]): Spread => {
  const sorted = [...samples].sort((a, b) => a - b);
  const at = (q: number): number =>
    sorted[Math.min(sorted.length - 1, Math.ceil(q * sorted.length) - 1)] ?? NaN;
  const round = (value: number): number => Math.round(value * 10) / 10;
  return { n: sorted.length, p50: round(at(0.5)), p99: round(at(0.99)), max: round(at(1)) };
};

/** Every measured row: an axis at a size, an operation, its times and its counted work. */
interface Row {
  axis: string;
  size: number;
  operation: string;
  ms?: Spread;
  counted?: Record<string, number>;
  /** Why the row is red; a red row fails the run. */
  red?: string;
  /** Why its counted window holds no sample to divide, which no listed red covers. */
  unsampled?: string;
}
const rows: Row[] = [];
const windows: Window[] = [];
/** Which window each row's counted work is read from, how many units it held, and the documents
 * plain Convex reads a unit, past twice which the row is red. */
const counting = new Map<Row, { window: string; units: number; plain?: number }>();

const timed = async <T>(name: string, run: () => Promise<T>): Promise<T> => {
  const first = Date.now() / 1000;
  // A window keeps its trailing 50 ms only up to the next one's start, so none counts a run twice.
  const before = windows.at(-1);
  if (before !== undefined && before.last > first) before.last = first;
  try {
    return await run();
  } finally {
    windows.push({ name, first, last: Date.now() / 1000 + 0.05 });
  }
};

const report = (row: Row, window?: string, units = 1, plain?: number): void => {
  rows.push(row);
  if (window !== undefined) counting.set(row, { window, units, plain });
  const ms = row.ms === undefined ? "" : ` p50 ${row.ms.p50} p99 ${row.ms.p99} max ${row.ms.max}`;
  const red = row.red === undefined ? "" : ` RED: ${row.red}`;
  console.log(
    `${row.axis} ${row.size} ${row.operation}${ms} ${JSON.stringify(row.counted ?? {})}${red}`,
  );
};

// ---- deployment ------------------------------------------------------------------------------

const scratch = mkdtempSync(join(tmpdir(), "scale-"));
const fetching = join(scratch, "fetch");
mkdirSync(fetching);
writeFileSync(
  join(fetching, "package.json"),
  JSON.stringify({ private: true, dependencies: { convex: "*" } }),
);
const backend = await Backend.open(`scale-${process.pid}`, CONVEX, fetching);
const project = join(scratch, "project");
mkdirSync(project);
writeFileSync(
  join(project, "package.json"),
  JSON.stringify({ private: true, dependencies: { convex: "*" } }),
);
// The demo's functions with one bench module beside them: `ranges:spent`, which runs a query with
// `args` through its page read (docs/spec/sync/pages.yaml, Transport), or its handler as plain Convex does, and answers the index ranges
// Convex counted (`ctx.meta.getTransactionMetrics`); and `ranges:rooted`, how the component roots
// an audience row, named by the lineage every member and the deployment name its room by
// (docs/spec/sync/peers.yaml, Room): keyed, keyless or unrooted (docs/spec/fields/sealed.yaml, Rooted). The copy sits under `target/` so the
// repository's packages resolve, with the demo's `lib/` and `comments/` beside it as its `../../lib`
// and `../comments` imports expect.
const demo = join(ROOT, "target/bench/scale-app/convex");
rmSync(join(ROOT, "target/bench/scale-app"), { recursive: true, force: true });
cpSync(join(ROOT, "demos/notes/convex"), demo, { recursive: true });
for (const beside of ["lib", "comments"])
  symlinkSync(join(ROOT, `demos/notes/${beside}`), join(ROOT, `target/bench/scale-app/${beside}`));
writeFileSync(
  join(demo, "ranges.ts"),
  `import { makeFunctionReference } from "convex/server";
import { v } from "convex/values";
import { components } from "./_generated/api";
import type { TableNames } from "./_generated/dataModel";
import { mutation, query } from "./_generated/server";

export const rooted = query({
  args: { table: v.string(), row: v.string() },
  handler: async (ctx, { table, row }) => {
    const id = ctx.db.normalizeId(table as TableNames, row);
    const held: unknown = id === null ? null : (await ctx.db.get(id))?.embedded;
    const lineage =
      typeof held === "object" && held !== null && "lineage" in held && typeof held.lineage === "string"
        ? held.lineage
        : row;
    const [rooted] = await ctx.runQuery(components.embedded.rows.rooted, {
      rows: [{ table, row: lineage }],
    });
    return rooted;
  },
});

export const entered = query({
  args: {
    entry: v.union(v.literal("none"), v.literal("rooted"), v.literal("lineages"), v.literal("named")),
    row: v.string(),
  },
  handler: async (ctx, { entry, row }) => {
    if (entry === "rooted")
      await ctx.runQuery(components.embedded.rows.rooted, { rows: [{ table: "spaces", row }] });
    if (entry === "lineages")
      await ctx.runQuery(components.embedded.rows.lineages, { rows: [{ table: "spaces", id: row }] });
    if (entry === "named")
      await ctx.runQuery(components.embedded.rows.named, { rows: [{ table: "spaces", lineage: row }] });
    return (await ctx.meta.getTransactionMetrics()).databaseQueries.used;
  },
});

// \`shapes:write\`'s inserts of one text a row, made by a mutation Embedded does not build.
export const outside = mutation({
  args: { group: v.string(), inserts: v.number(), body: v.string() },
  handler: async (ctx, { group, inserts, body }) => {
    const ids = [];
    for (let at = 0; at < inserts; at++)
      ids.push(await ctx.db.insert("shaped", { group, body, f0: body }));
    return ids;
  },
});

// The shapes axis's typed row of \`group\` in \`table\`, as the deployment holds it: its \`f0\`.
export const typed = query({
  args: { table: v.union(v.literal("shaped"), v.literal("plainShaped")), group: v.string() },
  handler: async (ctx, { table, group }) => {
    const row =
      table === "shaped"
        ? await ctx.db.query("shaped").withIndex("by_group", (q) => q.eq("group", group)).first()
        : await ctx.db.query("plainShaped").withIndex("by_group", (q) => q.eq("group", group)).first();
    return row?.f0 ?? null;
  },
});

// Whether any of the deployment's scheduled jobs is still to run: a settle a push scheduled runs
// before this answers 0.
export const pending = query({
  args: {},
  handler: async (ctx) =>
    (await ctx.db.system
      .query("_scheduled_functions")
      .filter((q) =>
        q.or(q.eq(q.field("state.kind"), "pending"), q.eq(q.field("state.kind"), "inProgress")),
      )
      .first()) === null
      ? 0
      : 1,
});

export const spent = query({
  args: { name: v.string(), args: v.any(), via: v.union(v.literal("pull"), v.literal("handler")) },
  handler: async (ctx, { name, args, via }) => {
    let code: string | null = null;
    if (via === "handler") await ctx.runQuery(makeFunctionReference<"query">(name), args);
    else {
      const pulled: { code?: string } = await ctx.runQuery(
        makeFunctionReference<"query">(\`_embedded/read/\${name}\`),
        { embeddedRead: { contract: ${JSON.stringify(CURRENT_WIRE_CONTRACT_ID)} }, args },
      );
      code = pulled.code ?? null;
    }
    return { ranges: (await ctx.meta.getTransactionMetrics()).databaseQueries.used, code };
  },
});
`,
);
// The demo's own functions as plain Convex runs them over its own tables, with no Embedded:
// `pages:list` beside the web demo (`scale/plain/main.ts`), `absorb` and a block's placement.
writeFileSync(
  join(demo, "plain.ts"),
  `import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";
import { mutation, query } from "./_generated/server";
import { member } from "./lib/access";
import { between } from "./lib/order";
import { room } from "./lib/room";

export const list = query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { space, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
        q.eq("space", space).eq("trashedAt", undefined),
      )
      .order("desc")
      .paginate(paginationOpts);
  },
});

export const children = query({
  args: { space: v.id("spaces"), parent: v.union(v.id("pages"), v.null()), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { space, parent, paginationOpts }) => {
    await member(ctx, space, "viewer");
    return await ctx.db
      .query("pages")
      .withIndex("by_space_and_parent_and_trashedAt_and_order", (q) =>
        q.eq("space", space).eq("parent", parent ?? undefined).eq("trashedAt", undefined),
      )
      .paginate(paginationOpts);
  },
});

export const edits = query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { space, paginationOpts }) => {
    const reader = await member(ctx, space, "viewer");
    const read = await ctx.db
      .query("pages")
      .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
        q.eq("space", space).eq("trashedAt", undefined),
      )
      .order("desc")
      .paginate(paginationOpts);
    const page = [];
    for (const row of read.page) {
      if (!(await room(ctx))) break;
      const block = await ctx.db
        .query("blocks")
        .withIndex("by_page_and_editedAt", (q) => q.eq("page", row._id))
        .order("desc")
        .first();
      const last =
        block?.editedAt !== undefined && block.editedAt > row.updatedAt
          ? { at: block.editedAt, user: block.editedBy }
          : { at: row.updatedAt, user: row.editedBy };
      let by = null;
      if (last.user !== undefined && last.user !== reader.user) {
        const other = await ctx.db
          .query("members")
          .withIndex("by_space_and_user", (q) => q.eq("space", row.space).eq("user", last.user))
          .unique();
        by = other?.name ?? null;
      }
      page.push({ page: row._id, at: last.at, by });
    }
    return { ...read, page };
  },
});

// blocks.ts's absorb as plain Convex runs it: \`block\`'s children follow \`into\`'s own, one patch
// of their plain \`parent\` and \`order\` a child, and \`block\` leaves the page.
export const absorb = mutation({
  args: { block: v.string(), into: v.string() },
  handler: async (ctx, { block: taken, into: kept }) => {
    const named = (key: string) =>
      ctx.db.query("blocks").withIndex("by_key", (q) => q.eq("key", key)).unique();
    const [block, into] = [await named(taken), await named(kept)];
    if (block === null || into === null) throw new Error("NOT_FOUND");
    await member(ctx, block.space, "editor");
    const level = (parent: typeof block._id) =>
      ctx.db
        .query("blocks")
        .withIndex("by_page_and_parent_and_order", (q) =>
          q.eq("page", block.page).eq("parent", parent),
        );
    const left = await level(block._id).collect();
    let low = (await level(into._id).order("desc").first())?.order ?? null;
    for (const child of left) {
      low = between(low, null);
      await ctx.db.patch(child._id, { parent: into._id, order: low });
    }
    await ctx.db.delete(block._id);
    return null;
  },
});

// The room placement a block's row stores, its units and room digest, as plain Convex reads it.
export const placed = query({
  args: { key: v.string() },
  handler: async (ctx, { key }) => {
    const block = await ctx.db.query("blocks").withIndex("by_key", (q) => q.eq("key", key)).unique();
    const held: unknown = block?.embedded;
    if (typeof held !== "object" || held === null) return null;
    const spelled = (bytes: unknown) =>
      bytes instanceof ArrayBuffer ? Array.from(new Uint8Array(bytes)) : null;
    return {
      units: "units" in held ? spelled(held.units) : null,
      room: "room" in held ? spelled(held.room) : null,
    };
  },
});
`,
);
// The shapes axis's synthetic app: one table of rows by `group`, `FIELDS` optional collaborative
// texts each, replicated (`shapes.ts`) and as its plain twin (the same handlers over a plain table),
// reusing its context as every Embedded module does (`twins.ts`) and not (`colds.ts`), so a shape's
// write, page and point read cost what they touch and nothing of the notes demo's own.
const FIELDS = 5;
const shapedFields = (text: string): string =>
  [
    "group: v.string()",
    "body: v.string()",
    ...Array.from({ length: FIELDS }, (_, k) => `f${k}: v.optional(${text})`),
  ].join(", ");
const schemaFile = join(demo, "schema.ts");
writeFileSync(
  schemaFile,
  readFileSync(schemaFile, "utf8").replace(
    "const schema = defineEmbeddedSchema({",
    `const schema = defineEmbeddedSchema({
  shaped: replicatedTable({ ${shapedFields("e.text()")} }).index("by_group", ["group"]),
  plainShaped: defineTable({ ${shapedFields("v.string()")} }).index("by_group", ["group"]),`,
  ),
);
// Each module, and its `Checked` twin whose handlers read their caller's user first, as an application's
// access check begins: a module of its own, so the import costs the others nothing.
for (const [module, table, imported, [mutation, query], typed] of [
  [
    "shapes",
    "shaped",
    `import { e } from "@estifanos-sh/convex-embedded/values";
import { replicated } from "./_embedded/shapes";`,
    ["replicated.mutation", "replicated.query"],
    "e.text()",
  ],
  [
    "twins",
    "plainShaped",
    `import { mutation, query } from "./_generated/server";

export const experimental_reuseContext = true;`,
    ["mutation", "query"],
    "v.string()",
  ],
  [
    "colds",
    "plainShaped",
    `import { mutation, query } from "./_generated/server";`,
    ["mutation", "query"],
    "v.string()",
  ],
] as const)
  for (const [suffix, check, open, close] of [
    ["", "", "", ""],
    [
      "Checked",
      `import { getAuthUserId } from "@convex-dev/auth/server";

const checked = (handler) => async (ctx, args) => {
  if ((await getAuthUserId(ctx)) === null) throw new Error("UNAUTHENTICATED");
  return await handler(ctx, args);
};
`,
      "checked(",
      ")",
    ],
  ] as const)
    writeFileSync(
      join(demo, `${module}${suffix}.ts`),
      `import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";
${imported.replace("_embedded/shapes", `_embedded/shapes${suffix}`)}
${check}
// Reads \`reads\` rows of \`group\`, patches \`edit\`'s field to \`body\`, then inserts \`inserts\` rows of
// \`body\` with \`fields\` collaborative texts of it.
export const write = ${mutation}({
  args: {
    group: v.string(),
    reads: v.number(),
    inserts: v.number(),
    fields: v.number(),
    body: v.string(),
    edit: v.optional(v.object({ id: v.id("${table}"), field: v.string() })),
  },
  handler: ${open}async (ctx, { group, reads, inserts, fields, body, edit }) => {
    if (reads > 0)
      await ctx.db.query("${table}").withIndex("by_group", (q) => q.eq("group", group)).take(reads);
    if (edit !== undefined) {
      if ((await ctx.db.get(edit.id)) === null) throw new Error("NOT_FOUND");
      await ctx.db.patch(edit.id, { [edit.field]: body });
    }
    const ids = [];
    for (let at = 0; at < inserts; at++) {
      const row = { group, body };
      for (let field = 0; field < fields; field++) row[\`f\${field}\`] = body;
      ids.push(await ctx.db.insert("${table}", row));
    }
    return ids;
  }${close},
});

// An editor's write of \`f0\` as it shows it after a keystroke: a held field's declared argument, which
// the deployment applies as the device's edits at the head (docs/spec/fields/merge.yaml, Both), or a
// plain column's whole value.
export const type = ${mutation}({
  args: { id: v.id("${table}"), f0: ${typed} },
  handler: ${open}async (ctx, { id, f0 }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("NOT_FOUND");
    await ctx.db.patch(id, { f0 });
  }${close},
});

// Edits \`f0\` of each of the 100 rows of \`group\` but the first \`unedited\`, a call after their insert.
export const touch = ${mutation}({
  args: { group: v.string(), unedited: v.number() },
  handler: ${open}async (ctx, { group, unedited }) => {
    const rows = await ctx.db
      .query("${table}")
      .withIndex("by_group", (q) => q.eq("group", group))
      .take(100);
    for (const row of rows.slice(unedited)) await ctx.db.patch(row._id, { f0: \`\${row.f0} edited\` });
  }${close},
});

export const page = ${query}({
  args: { group: v.string(), paginationOpts: paginationOptsValidator },
  handler: ${open}async (ctx, { group, paginationOpts }) =>
    await ctx.db
      .query("${table}")
      .withIndex("by_group", (q) => q.eq("group", group))
      .paginate(paginationOpts)${close},
});

export const get = ${query}({
  args: { id: v.id("${table}") },
  handler: ${open}async (ctx, { id }) => await ctx.db.get(id)${close},
});

export const latest = ${query}({
  args: { group: v.string() },
  handler: ${open}async (ctx, { group }) =>
    await ctx.db
      .query("${table}")
      .withIndex("by_group", (q) => q.eq("group", group))
      .order("desc")
      .first()${close},
});
`,
    );
const platform = join(
  ROOT,
  "node_modules/@estifanos-sh/convex-embedded/dist/internal/platform.mjs",
);
const app = join(ROOT, "target/bench/scale-app");
const localDir = join(ROOT, "demos/notes/local");
// Each module's generated builders, as `tools/generate.ts` writes the demo's; `pack` compiles below.
const shapedSchema: { default: { analysis: Project["analysis"] } } = await import(
  pathToFileURL(schemaFile).href
);
await (
  await Bundle.open(
    new Project({
      analysis: shapedSchema.default.analysis,
      convexDir: demo,
      local: [localDir],
      root: app,
    }),
  )
).generated.write();
// `FRESH_TTL` shortens Convex Auth's access tokens, so `fresh` idles past one's lifetime sooner.
if (process.env.FRESH_TTL !== undefined) {
  const auth = join(demo, "auth.ts");
  writeFileSync(
    auth,
    readFileSync(auth, "utf8").replace(
      "setupConvexAuth({ component: components.auth })",
      `setupConvexAuth({ component: components.auth, accessTokenTtlSeconds: ${Number(process.env.FRESH_TTL)} })`,
    ),
  );
}
writeFileSync(join(project, "convex.json"), JSON.stringify({ functions: relative(project, demo) }));
const options = { cwd: project, env: backend.env };
await exec(CONVEX, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], options);
// A backend holds a component's modules in memory only where the component stood at its boot
// (convex-backend `APP_TABLES_TO_LOAD_IN_MEMORY`). Until it restarts, each call into a component
// this deploy installed reads every one of that component's modules from the database.
await backend.restart();

/** The reads of a component's module rows that function runs sent to the database. */
const moduleScans = async (): Promise<number> =>
  await backend.metric("persistence_index_scans_total", {
    caller: "function_runner",
    table: "_modules",
  });

/**
 * Redeploys the demo with the linear bench's call stamps (`linear/convex/calls.ts`) on, or as it
 * was: on, every module installs them and the pull is wrapped, so each component call a write or
 * a rerun makes, and each syscall's start and end, is a stamped line of its run's log. The stamps
 * cost time, so only the `stamped` window runs under them.
 */
const unstamped = new Map(
  readdirSync(demo)
    .filter(
      (name) => name.endsWith(".ts") && !/^(schema|convex\.config|auth\.config)\.ts$/.test(name),
    )
    .map((name) => [name, readFileSync(join(demo, name), "utf8")] as const),
);
const stamped = async (on: boolean): Promise<void> => {
  const calls = join(ROOT, "packages/embedded/bench/linear/convex/calls.ts");
  for (const [name, source] of unstamped) {
    writeFileSync(
      join(demo, name),
      on ? `import { Calls } from ${JSON.stringify(calls)};\nvoid Calls;\n${source}` : source,
    );
  }
  for (const flag of ["EMBEDDED_BENCH_STARTS", "EMBEDDED_BENCH_PULLS"])
    await exec(CONVEX, on ? ["env", "set", flag, "1"] : ["env", "remove", flag], options);
  await exec(CONVEX, ["dev", "--once", "--typecheck", "disable", "--codegen", "disable"], options);
};
mkdirSync(OUT, { recursive: true });
const logPath = join(OUT, "functions.jsonl");
const logs = LogTail.open(
  CONVEX,
  ["logs", "--jsonl", "--success", "--history"],
  { cwd: project, env: { ...process.env, ...backend.env } },
  logPath,
);

// The demo's generated module with its device-only modules by absolute URL, as the platform's
// `pack` command lays it out for a Node device.
const keyFile = join(scratch, "pack.pem");
writeFileSync(keyFile, signingKey);
const packed = join(scratch, "app");
await exec(process.execPath, [platform, "pack", app, packed, "contract", "--local", localDir], {
  env: { CONVEX_EMBEDDED_SIGNING_KEY_FILE: keyFile },
});
const application = join(packed, "contract.ts");
const locals = readdirSync(localDir).flatMap((file) =>
  file.endsWith(".ts") ? [file.slice(0, -3)] : [],
);
const local = (name: string) => pathToFileURL(join(localDir, `${name}.ts`)).href;
writeFileSync(
  application,
  [
    `export * from ${JSON.stringify(pathToFileURL(join(demo, "_embedded/contract.ts")).href)};`,
    `export const localModules = ${JSON.stringify(Object.fromEntries(locals.map((n) => [`local/${n}`, local(n)])))};`,
  ].join("\n"),
);

// ---- the hosted writer: the deployment's functions as a signed-in client calls them ----------

const passkeyFile = join(scratch, "scale.passkey");
const passkey = new Passkey(passkeyFile, ORIGIN);
let tokens: Tokens = await passkey.signIn(backend.url, USER);

class Hosted {
  private client = new ConvexHttpClient(backend.url, { logger: false });
  private socket: ConvexClient | undefined;
  private tokens: Tokens;
  constructor(signed: Tokens) {
    this.tokens = signed;
    this.client.setAuth(signed.access);
  }

  /** A refresh Convex Auth refuses, its session evicted past the user's 100, signs in again. */
  private async refresh(): Promise<void> {
    this.tokens =
      (await Passkey.refreshed(backend.url, this.tokens.refresh)) ??
      (await passkey.signIn(backend.url, USER));
    this.client.setAuth(this.tokens.access);
  }
  async query(name: string, args: Record<string, Value>): Promise<unknown> {
    try {
      return await this.client.query(makeFunctionReference<"query">(name), args);
    } catch (error) {
      if (!/Unauthenticated|NOT_SIGNED|InvalidAuthHeader|expired/.test(String(error))) throw error;
      await this.refresh();
      return await this.client.query(makeFunctionReference<"query">(name), args);
    }
  }

  /** A watch of `name` as this session: `answered` takes each answer the deployment sends. */
  watch(name: string, args: Record<string, Value>, answered: (value: unknown) => void): () => void {
    this.socket ??= this.signedSocket();
    return this.socket.onUpdate(makeFunctionReference<"query">(name), args, answered);
  }

  /** Closes this session's socket, if a watch opened one. */
  async close(): Promise<void> {
    await this.socket?.close();
  }

  private signedSocket(): ConvexClient {
    const socket = new ConvexClient(backend.url, { logger: false });
    socket.setAuth(async ({ forceRefreshToken }) => {
      if (forceRefreshToken) await this.refresh();
      return this.tokens.access;
    });
    return socket;
  }

  async mutation(name: string, args: Record<string, Value>): Promise<unknown> {
    try {
      return await this.client.mutation(makeFunctionReference<"mutation">(name), args);
    } catch (error) {
      if (!/Unauthenticated|NOT_SIGNED|InvalidAuthHeader|expired/.test(String(error))) throw error;
      await this.refresh();
      return await this.client.mutation(makeFunctionReference<"mutation">(name), args);
    }
  }
}
const hosted = new Hosted(tokens);

/** The deployment's answers as a watch: each ends a wait when the state it waits for lands. */
const watcher = new ConvexClient(backend.url);

/**
 * Waits until the deployment holds the space `id` rooted as `kind`. The root rides with the push
 * inserting its maker's membership and lands in that push's transaction (docs/spec/sync/keys.yaml,
 * Borne), so this waits only for the watch to see that push.
 */
const rooted = (id: string, kind: "keyed" | "keyless"): Promise<void> =>
  new Promise((resolve) => {
    const stop = watcher.onUpdate(
      makeFunctionReference<"query">("ranges:rooted"),
      { table: "spaces", row: id },
      (state) => {
        if (state !== kind) return;
        stop();
        resolve();
      },
    );
  });

// ---- devices ---------------------------------------------------------------------------------

class Device {
  private readonly child: ChildProcess;
  private readonly pending = new Map<number, PromiseWithResolvers<unknown>>();
  private next = 0;
  readonly store: string;

  /** `url`: where it reaches the deployment, a relay's where the device is some way from it. */
  constructor(store: string, url: string) {
    this.store = store;
    this.child = spawn(
      process.execPath,
      [
        "--import",
        join(ROOT, "packages/embedded/bench/scale/hook.ts"),
        join(ROOT, "packages/embedded/bench/scale/device.ts"),
        application,
        url,
        passkeyFile,
        ORIGIN,
        USER,
      ],
      { stdio: ["pipe", "pipe", "inherit"], cwd: ROOT },
    );
    this.child.once("exit", (code) => {
      for (const waiting of this.pending.values())
        waiting.reject(new Error(`device exited ${String(code)}`));
      this.pending.clear();
    });
    createInterface({ input: this.child.stdout ?? process.stdin }).on("line", (line) => {
      let said: Record<string, unknown> | undefined;
      try {
        said = record(JSON.parse(line));
      } catch {
        return;
      }
      const waiting = this.pending.get(Number(said?.id));
      if (waiting === undefined) return;
      this.pending.delete(Number(said?.id));
      const error = text(said?.error);
      if (error !== undefined) waiting.reject(new Error(error));
      else waiting.resolve(said?.answer);
    });
  }

  ask<T = Record<string, number>>(op: string, request: Record<string, unknown> = {}): Promise<T> {
    const id = this.next++;
    const waiting = Promise.withResolvers<unknown>();
    // A device that exits fails what it was asked; a caller that stopped waiting never hears it.
    waiting.promise.catch(() => undefined);
    this.pending.set(id, waiting);
    this.child.stdin?.write(`${JSON.stringify({ id, op, ...request })}\n`);
    return waiting.promise as Promise<T>;
  }

  start(online = true) {
    return this.ask("start", { path: join(this.store, "store.db"), online });
  }

  hold(tag: string, name: string, args: Record<string, Value> = {}) {
    return this.ask<{ ms: number; bytes: number; rows: number }>("hold", {
      tag,
      name,
      args,
      parallel: true,
    });
  }

  split(tag: string, name: string, args: Record<string, Value>, numItems: number) {
    return this.ask<{ ms: number; bytes: number; rows: number }>("split", {
      tag,
      name,
      args,
      numItems,
      parallel: true,
    });
  }

  until(tag: string, needle: string) {
    return this.ask<{ ms: number; answers: number }>("until", { tag, needle, parallel: true });
  }

  mutate(name: string, args: Record<string, Value>) {
    return this.ask<{ ms: number; value: unknown }>("mutate", { name, args });
  }

  async end(): Promise<void> {
    if (this.child.exitCode !== null) return;
    const exited = new Promise((resolve) => this.child.once("exit", resolve));
    this.child.stdin?.write(`${JSON.stringify({ id: -1, op: "exit" })}\n`);
    await exited;
  }
}

let stores = 0;
const started: Device[] = [];
const device = (url = backend.url): Device => {
  const made = new Device(join(scratch, `store-${stores++}`), url);
  started.push(made);
  return made;
};

/**
 * The user's first device, which minted the account's key and so writes every space's keyring:
 * every axis's writes are its, as one person's laptop. A second device of the account reads.
 */
let writer: Device | undefined;
const writing = async (): Promise<Device> => {
  if (writer !== undefined) return writer;
  writer = device();
  await writer.start();
  return writer;
};

/** The link code `linked` last spent, which the writer shows until the device it added rotates it. */
let spent: string | undefined;

/**
 * Joins `reader`, started, to the writer's account with the code the writer shows
 * (docs/spec/sync/keys.yaml, Unlock), as a person adds their second device before using it: a
 * device the account never added verifies no keyring and so keeps none (Held).
 */
const linked = async (reader: Device): Promise<void> => {
  const owner = await writing();
  spent = await owner.ask<string>("code", { after: spent });
  await reader.mutate("_embedded/keys:unlock", { value: spent });
  await reader.hold("keys", "_embedded/keys:state");
  await reader.until("keys", '"kind":"unlocked"');
  await reader.ask("drop", { tag: "keys" });
};

// ---- seeding ---------------------------------------------------------------------------------

/**
 * A shared space made by a device (its `readers` row is a keyring's, which only a device writes),
 * by the id the deployment gave it once the device's push landed.
 */
const space = async (owner: Device, name: string): Promise<string> => {
  await owner.mutate("spaces:create", { kind: "shared", name });
  await owner.ask("idle");
  const id = await named(hosted, name);
  await rooted(id, "keyless");
  return id;
};

/**
 * A private space made by `owner`, its name and `count` top-level pages' titles sealed to it on
 * that device, which alone holds its key (docs/spec/fields/sealed.yaml, Audience): the id the
 * deployment gave it, the caller's newest space, since its name reaches the deployment sealed.
 */
const sealed = async (owner: Device, name: string, count: number): Promise<string> => {
  await owner.mutate("spaces:create", { kind: "private", name });
  await owner.ask("idle");
  const id = await newest(hosted);
  await rooted(id, "keyed");
  for (let at = 0; at < count; at++)
    await owner.mutate("pages:create", { space: id, parent: null, after: null, title: note(at) });
  return id;
};

/** The title of the `at`th page a seed writes. */
const note = (at: number): string => `Note ${at} ${"lorem ipsum ".repeat(3)}`;

/**
 * Where `spaces:list` was last read through: a new space lists after every earlier one, so each
 * lookup pages on from there rather than from the first space.
 */
const through = new Map<object, string | null>();

/** The id of the caller's space named `name`, paging `spaces:list` on from where it last stopped. */
const named = async (
  client: { query(name: string, args: Record<string, Value>): Promise<unknown> },
  name: string,
): Promise<string> => {
  for (let cursor = through.get(client) ?? null; ;) {
    const listed = record(
      await client.query("spaces:list", { paginationOpts: { numItems: PAGE, cursor } }),
    );
    const page = listed?.page;
    for (const row of Array.isArray(page) ? page : []) {
      const id = text(record(record(row)?.space)?._id);
      if (text(record(record(row)?.name)?.name) === name && id !== undefined) return id;
    }
    if (listed?.isDone === true) throw new Error(`no space ${name} on the deployment`);
    cursor = text(listed?.continueCursor) ?? null;
    through.set(client, cursor);
  }
};

/**
 * The deployment's id of the caller's space named `name`, once its push lands: a watch of the page
 * of `spaces:list` that {@link named} last stopped at, where a space the caller makes is listed.
 */
const madeSpace = (writer: Hosted, name: string): Promise<string> =>
  new Promise((resolve) => {
    const stop = writer.watch(
      "spaces:list",
      { paginationOpts: { numItems: PAGE, cursor: through.get(writer) ?? null } },
      (listed) => {
        const page = record(listed)?.page;
        for (const row of Array.isArray(page) ? page : []) {
          const id = text(record(record(row)?.space)?._id);
          if (text(record(record(row)?.name)?.name) !== name || id === undefined) continue;
          stop();
          resolve(id);
          return;
        }
      },
    );
  });

/** The id of the caller's newest space: the last row of `spaces:list`'s last page. */
const newest = async (client: {
  query(name: string, args: Record<string, Value>): Promise<unknown>;
}): Promise<string> => {
  let last: string | undefined;
  for (let cursor = through.get(client) ?? null; ;) {
    const listed = record(
      await client.query("spaces:list", { paginationOpts: { numItems: PAGE, cursor } }),
    );
    const page = listed?.page;
    for (const row of Array.isArray(page) ? page : [])
      last = text(record(record(row)?.space)?._id) ?? last;
    if (listed?.isDone === true) {
      if (last === undefined) throw new Error("no space on the deployment");
      return last;
    }
    cursor = text(listed?.continueCursor) ?? null;
    through.set(client, cursor);
  }
};

/**
 * Pages one `samples:filled` transaction writes, three rows and their revisions each: each page
 * reads a few index ranges, and the transaction asks the component how its space is rooted once,
 * so a thousand overflow Convex's 4,096 a transaction.
 */
const FILLED = 250;

/**
 * `count` top-level pages at the end of `space` through the internal `samples:filled`, called as
 * the deployment's admin through Convex's HTTP API.
 */
const fill = async (space: string, count: number, from = 0): Promise<void> => {
  for (let at = from; at < from + count; at += FILLED) {
    const answer = await fetch(`${backend.url}/api/mutation`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Convex ${backend.key}` },
      body: JSON.stringify({
        path: "samples:filled",
        args: { space, from: at, count: Math.min(FILLED, from + count - at) },
        format: "json",
      }),
    });
    const body = record(await answer.json());
    if (body?.status !== "success") throw new Error(`samples:filled: ${JSON.stringify(body)}`);
  }
};

/** `count` pages in `space` through `pages:create`, a hosted call each: their ids and times. */
const seedPages = async (
  space: string,
  count: number,
  from = 0,
  writer = hosted,
): Promise<{ ids: string[]; ms: number[]; refused?: string }> => {
  const ids: string[] = [];
  const ms: number[] = [];
  for (let at = from; at < from + count; at++) {
    const began = performance.now();
    try {
      ids.push(
        text(
          await writer.mutation("pages:create", {
            space,
            parent: null,
            after: null,
            title: note(at),
          }),
        ) ?? "",
      );
    } catch (error) {
      return { ids, ms, refused: `${at}: ${String(error).slice(0, 300)}` };
    }
    ms.push(performance.now() - began);
  }
  return { ids, ms };
};

/** The 12 creates a person makes in a burst, and the bursts measured a size. */
const BURST = 12;
const BURSTS = 10;
/** Runs measured under the call stamps a size. */
const STAMPED = 20;

/**
 * The same writes and rerun under the call stamps, read back from the function log once it
 * settles: each function's component calls a run, and `pages:editTitle`'s time split by syscall.
 */
const stampedRun = async (
  size: number,
  id: string,
  ids: readonly string[],
  cold: Device,
  owner: Device,
): Promise<void> => {
  await stamped(true);
  await timed(`pages ${size} stamped`, async () => {
    for (let at = 0; at < STAMPED; at++) {
      await hosted.mutation("pages:create", {
        space: id,
        parent: null,
        after: null,
        title: `Stamped ${size}-${at}`,
      });
      const needle = `Stamped moved ${size}-${at}`;
      const seen = cold.until("pages", needle);
      await hosted.mutation("pages:editTitle", {
        space: id,
        id: ids[(at * 7919) % ids.length] ?? "",
        title: needle,
      });
      await seen;
      await owner.ask("burst", {
        name: "pages:create",
        list: [{ space: id, parent: null, after: null, title: `Stamped pushed ${size}-${at}` }],
      });
    }
  });
  await stamped(false);
};

/** The lines that end the syscall a start line began: a component call, an application call, an op. */
const ENDS = new Set(["embedded-bench-call", "embedded-bench-run", "embedded-bench-op"]);

/**
 * Each stamped line of an event: its first message, the rest, its time in ms, and whether a
 * record's run logged it under its tag (a push's call back into the application).
 */
const stamps = (event: Record<string, unknown>) =>
  (Array.isArray(event.logLines) ? event.logLines : []).flatMap((line: unknown) => {
    const held = record(line);
    const messages = (Array.isArray(held?.messages) ? held.messages : []).map((each: unknown) =>
      String(each).replaceAll("'", ""),
    );
    const tagged = messages[0]?.startsWith(WIRE_SURFACE.recordTag) === true;
    const [mark, ...rest] = tagged ? messages.slice(1) : messages;
    const stamp = Number(held?.timestamp);
    return mark?.startsWith("embedded-bench-") === true && Number.isFinite(stamp)
      ? [{ mark, rest, tagged, at: stamp > 1e12 ? stamp : stamp * 1000 }]
      : [];
  });

/**
 * A run's wall time split by its stamped lines: each syscall from its start line to its end line
 * (`db <op>` or `call <target>`), and the JavaScript before each, from the previous syscall's end
 * or the run's start (`js before <label>`), with the JavaScript after the last as `js after`.
 */
const split = (event: Record<string, unknown>): Record<string, number> => {
  const start = Number(event.executionTimestamp) * 1000;
  const out: Record<string, number> = {};
  const add = (label: string, ms: number) => (out[label] = (out[label] ?? 0) + Math.max(0, ms));
  let free = start;
  let open: { label: string; at: number } | undefined;
  for (const { mark, rest, at } of stamps(event).filter(({ tagged }) => !tagged)) {
    if (mark === "embedded-bench-start") {
      const target = rest[0] ?? "";
      const label = target.startsWith("1.0/")
        ? `db ${target.slice(4)}`
        : `call ${target.replace(/^.*Component\//, "")}`;
      add(`js before ${label}`, at - free);
      open = { label, at };
    } else if (open !== undefined && ENDS.has(mark)) {
      add(open.label, at - open.at);
      open = undefined;
      free = at;
    }
  }
  add("js after", start + Number(event.executionTime) * 1000 - free);
  return out;
};

/**
 * While a web space grows (its bulk fill and its seed, plain Convex's list held beside the demo's):
 * each side's runs, the documents they read and the most one run read, and the runs that failed.
 * The held page splits as plain Convex's hook does (queries/pagination.yaml, Split), so red where
 * one pull run reads more than twice what plain's most expensive run does, or any fails; red where,
 * between one fill and the next, the held list's most expensive page read is more than twice
 * plain's, or the first held read after the first fill reads less than half of plain's, which
 * Convex's journal pins to the fill (queries/pagination.yaml, Journal); and red where any pull
 * redacted an error (docs/spec/errors/redaction.yaml, Always).
 */
/** A device's pull: `embedded:pull`, or a page's read (docs/spec/sync/pages.yaml, Transport). */
const pulled = (name: string | undefined): boolean =>
  name === "embedded:pull" || name?.startsWith("_embedded/read/") === true;

/** docs/spec/mutations/replay.yaml, Transport: the function `event` logs, a module's transport
 * named as the push it is. */
const functionOf = (event: Record<string, unknown>): string => {
  const name = text(event.identifier) ?? "";
  return name.startsWith(`${WIRE_SURFACE.transport}/`) && name.endsWith(`:${WIRE_SURFACE.run}`)
    ? "embedded:push"
    : name;
};

/**
 * A read of a page the web demo's space list holds: one write reruns only the pages whose range it
 * falls in, as plain Convex invalidates them, whatever number of pages the list holds.
 */
const LIST_READS = new Set(["_embedded/read/pages:list", "_embedded/read/pages:edits"]);

/** The most reads of a page the list holds after any one push in `events`, a create pushing once. */
const listRerunsMost = (events: readonly Record<string, unknown>[]): number => {
  const pushes = events
    .filter((event) => functionOf(event) === "embedded:push")
    .map((event) => Number(event.timestamp));
  const after = new Map<number, number>();
  for (const event of events) {
    if (!LIST_READS.has(text(event.identifier) ?? "") || event.cachedResult === true) continue;
    const at = pushes.filter((push) => push <= Number(event.timestamp)).length;
    if (at === 0) continue;
    after.set(at, (after.get(at) ?? 0) + 1);
  }
  return Math.max(0, ...after.values());
};

const grownRows = (events: readonly Record<string, unknown>[]): void => {
  const sizes = new Map<string, Window[]>();
  for (const window of windows) {
    const size = /^web (\d+) grow$/.exec(window.name)?.[1];
    if (size !== undefined) sizes.set(size, [...(sizes.get(size) ?? []), window]);
  }
  for (const [size, grown] of sizes) {
    const side = (named: (name: string | undefined) => boolean) => {
      const runs = events.filter(
        (event) =>
          named(text(event.identifier)) &&
          typeof event.timestamp === "number" &&
          grown.some(
            (window) =>
              typeof event.timestamp === "number" &&
              window.first <= event.timestamp &&
              event.timestamp <= window.last + 5,
          ),
      );
      const docs = runs.map((event) => {
        const usage = event.usageStats;
        return typeof usage === "object" && usage !== null && "databaseReadDocuments" in usage
          ? Number(usage.databaseReadDocuments)
          : 0;
      });
      return {
        runs: runs.length,
        docs: docs.reduce((a, b) => a + b, 0),
        most: Math.max(0, ...docs),
        failed: runs.filter((event) => event.error !== undefined && event.error !== null).length,
        // docs/spec/errors/redaction.yaml, Always
        redacted: runs.filter(
          (event) =>
            Array.isArray(event.logLines) &&
            event.logLines.some((line) => record(line)?.level === "ERROR"),
        ).length,
      };
    };
    const held = side(pulled);
    const plain = side((name) => name === "plain:list");
    const over = plain.runs > 0 && held.most > 2 * plain.most;
    const idle =
      held.runs === 0 || plain.runs === 0
        ? { unsampled: `the held list ran ${held.runs} pulls and plain's ${plain.runs}` }
        : {};
    report({
      axis: "web",
      size: Number(size),
      operation: "grow: the held list's pulls beside plain Convex's list",
      counted: {
        pulls: held.runs,
        pullDocs: held.docs,
        pullMost: held.most,
        pullsFailed: held.failed,
        plainRuns: plain.runs,
        plainDocs: plain.docs,
        plainMost: plain.most,
      },
      ...idle,
      ...(held.failed > 0 || over
        ? {
            red: `${held.failed} pulls failed, the most one read ${held.most} where plain's read ${plain.most}`,
          }
        : {}),
    });
    const fills = events
      .filter(
        (event) =>
          event.identifier === "samples:filled" &&
          typeof event.timestamp === "number" &&
          grown.some(
            (window) =>
              typeof event.timestamp === "number" &&
              window.first <= event.timestamp &&
              event.timestamp < window.last,
          ),
      )
      .map((event) => Number(event.timestamp))
      .sort((a, b) => a - b);
    const reads = (name: string, from: number, to: number): number[] =>
      events
        .filter(
          (event) =>
            event.identifier === name &&
            typeof event.timestamp === "number" &&
            from <= event.timestamp &&
            event.timestamp < to,
        )
        .map((event) => {
          const usage = record(event.usageStats);
          return Number(usage?.databaseReadDocuments ?? 0);
        });
    const last = Math.max(0, ...grown.map((window) => window.last + 5));
    const perFill = fills.map((at, index) => {
      const to = fills[index + 1] ?? last;
      return {
        held: Math.max(0, ...reads("_embedded/read/pages:list", at, to)),
        plain: Math.max(0, ...reads("plain:list", at, to)),
      };
    });
    const overFills = perFill.filter(({ held, plain }) => plain > 0 && held > 2 * plain).length;
    const worst = Math.max(0, ...perFill.map(({ held }) => held));
    const first = fills[0];
    const firstHeld =
      first === undefined ? 0 : (reads("_embedded/read/pages:list", first, last)[0] ?? 0);
    const firstPlain = first === undefined ? 0 : (reads("plain:list", first, last)[0] ?? 0);
    const unpinned = 2 * firstHeld < firstPlain;
    report({
      axis: "web",
      size: Number(size),
      operation: "grow: each fill's held page reads beside plain Convex's, the first fill answered",
      counted: {
        fills: fills.length,
        fillsOver: overFills,
        heldMost: worst,
        plainMost: Math.max(0, ...perFill.map(({ plain }) => plain)),
        firstHeld,
        firstPlain,
      },
      ...(overFills > 0 || unpinned
        ? {
            red: `${overFills} of ${fills.length} fills read a held page past twice plain's (most ${worst}); the first fill's first held read ${firstHeld} where plain's read ${firstPlain}`,
          }
        : {}),
    });
    report({
      axis: "web",
      size: Number(size),
      operation: "grow: the held list's split halves answer, no pull redacting an error",
      counted: { pulls: held.runs, pullsRedacted: held.redacted },
      ...idle,
      ...(held.redacted > 0 ? { red: `${held.redacted} pulls redacted an error` } : {}),
    });
  }
};

/**
 * Whether a shape's counts leave `event` out: the bench's own `ranges:` watch, and the runs of an
 * application component other than Embedded (Convex Auth's sign-in loop), which neither arm's
 * calls make (storage/component/tables.md, Crossed).
 */
const unshaped = (event: Record<string, unknown>): boolean => {
  const component = event.componentPath;
  return (
    (text(event.identifier) ?? "").startsWith("ranges:") ||
    (typeof component === "string" && component !== "" && component !== "embedded")
  );
};

/** Convex's words for a function run past its execution limit, which its log's `error` holds. */
const TIMED_OUT = "Function execution timed out";

/**
 * Each write shape's counted work a call beside its plain twin's, from `events`: two verdicts, each
 * red past the twin's. The documents its pushes read and write, plus each record's own admission
 * row, which holds its receipt in its slot, and the `mints` row of each row it inserts, which reads
 * none (docs/spec/fields/log.yaml, Snapshot; fields/lineage.yaml, Filed; mutations/admission.yaml,
 * Slot; principles.Cost). And its runs, its attempts that lost an optimistic concurrency race, and
 * the Embedded crossings its pushes made under the call stamps, at most one a push
 * (docs/spec/fields/log.yaml, Hold). A shape any of whose runs timed out is not measured: the
 * host's load and the resends it caused counted, never the design's cost.
 */
const pushedCountRows = (events: readonly Record<string, unknown>[]): void => {
  const sizes = new Set<number>();
  for (const window of windows) {
    const size = /^shapes (\d+) /.exec(window.name)?.[1];
    if (size !== undefined) sizes.add(Number(size));
  }
  for (const size of sizes) {
    const documents: Record<string, number> = {};
    const runs: Record<string, number> = {};
    const [unread, unstamped, over, busy]: string[][] = [[], [], [], []];
    for (const { name, write, checked } of shapes) {
      if (write === undefined) continue;
      const calls = SAMPLES * (write.records ?? 1) * (write.writers ?? 1);
      const side = (identifier: string, arm: string) => {
        const found = windows.find((one) => one.name === `shapes ${size} ${name} ${arm}`);
        const tally = { runs: 0, unmetered: 0, reads: 0, writes: 0, all: 0, lost: 0, timed: 0 };
        for (const event of events) {
          const named = functionOf(event);
          if (unshaped(event) || typeof event.timestamp !== "number") continue;
          if (found === undefined || event.timestamp < found.first || event.timestamp >= found.last)
            continue;
          tally.all += 1;
          if (event.occInfo) tally.lost += 1;
          if (text(event.error)?.includes(TIMED_OUT) === true) tally.timed += 1;
          if (named !== identifier) continue;
          const usage = record(event.usageStats);
          const read = Number(usage?.databaseReadDocuments);
          const wrote = Number(usage?.databaseWriteDocuments);
          if (!Number.isFinite(read) || !Number.isFinite(wrote)) {
            tally.unmetered += 1;
            continue;
          }
          tally.runs += 1;
          tally.reads += read;
          tally.writes += wrote;
        }
        return tally;
      };
      // Shown a call, rounded; compared as totals, so one document more in all the calls is red.
      const per = (value: number): number => Math.round((value / calls) * 10) / 10;
      const push = side("embedded:push", "device");
      const plain = side(checked === true ? "twinsChecked:write" : "twins:write", "plain");
      const own = 1 + (write.inserts ?? 0);
      const stamped = rows.find(
        (row) =>
          row.axis === "shapes" &&
          row.size === size &&
          row.operation === `crossings: ${name}: embedded:push`,
      )?.counted;
      const crossed = stamped?.unstamped === 0 ? stamped.embeddedMost : undefined;
      const unlogged =
        push.runs === 0 || plain.runs < calls || push.unmetered + plain.unmetered > 0;
      if (unlogged)
        unread.push(
          `${name}: the logs hold ${push.runs} metered pushes and ${plain.runs} metered plain runs (${push.unmetered + plain.unmetered} without usage) for ${calls} calls`,
        );
      if (push.timed + plain.timed > 0) {
        unread.push(
          `${name}: ${push.timed} of its pushes and ${plain.timed} of its plain runs timed out, so its counts are the host's load and its retries`,
        );
        for (const key of ["pushReads", "pushWrites", "plainReads", "plainWrites"])
          documents[`${name}: ${key}`] = NaN;
        for (const key of ["runs", "plainRuns", "lost", "plainLost", "crossingsMost"])
          runs[`${name}: ${key}`] = NaN;
        continue;
      }
      Object.assign(documents, {
        [`${name}: pushReads`]: per(push.reads),
        [`${name}: pushWrites`]: per(push.writes),
        [`${name}: plainReads`]: per(plain.reads),
        [`${name}: plainWrites`]: per(plain.writes),
      });
      Object.assign(runs, {
        [`${name}: runs`]: per(push.all),
        [`${name}: plainRuns`]: per(plain.all),
        [`${name}: lost`]: per(push.lost),
        [`${name}: plainLost`]: per(plain.lost),
        [`${name}: crossingsMost`]: crossed ?? NaN,
      });
      if (crossed === undefined)
        unstamped.push(
          stamped === undefined
            ? `${name}: no push of it ran under the call stamps`
            : `${name}: ${stamped.unstamped} of its ${stamped.runs} stamped pushes logged no stamp`,
        );
      if (
        !unlogged &&
        (push.reads > plain.reads + own * calls || push.writes > plain.writes + own * calls)
      )
        over.push(
          `${name}: its ${calls} calls' pushes read ${push.reads} and wrote ${push.writes} where its plain twin read ${plain.reads} and wrote ${plain.writes}, and each record owns ${own} more`,
        );
      if (push.all > plain.all || push.lost > plain.lost || (crossed ?? 0) > 1)
        busy.push(
          `${name}: its ${calls} calls ran ${push.all} functions, ${push.lost} of them lost to a conflict, where its plain twin ran ${plain.all} and lost ${plain.lost}; its pushes crossed into Embedded at most ${crossed} times`,
        );
    }
    const verdict = (unsampled: readonly string[], red: readonly string[]) => ({
      ...(unsampled.length === 0 ? {} : { unsampled: unsampled.join("; ") }),
      ...(red.length === 0 ? {} : { red: red.join("; ") }),
    });
    report({
      axis: "shapes",
      size,
      operation: "pushed: documents each write's push reads and writes beside its plain twin",
      counted: documents,
      ...verdict(unread, over),
    });
    report({
      axis: "shapes",
      size,
      operation:
        "runs: each write's runs, lost attempts and crossings a call beside its plain twin",
      counted: runs,
      ...verdict([...unread, ...unstamped], busy),
    });
  }
};

/**
 * The calls an Embedded component makes back into the application within a run: each component
 * call of the run inside which the application's own syscalls started, told by the stamped start
 * lines (Convex logs a callback's lines in its caller's run). The push's one crossing makes none
 * (docs/spec/fields/log.yaml, Hold).
 */
const called = (event: Record<string, unknown>): number => {
  const open: { embedded: boolean; back: boolean }[] = [];
  let back = 0;
  for (const { mark, rest } of stamps(event)) {
    if (mark === "embedded-bench-start") {
      const inside = open.at(-1);
      if (inside?.embedded === true && !inside.back) {
        inside.back = true;
        back += 1;
      }
      open.push({ embedded: (rest[0] ?? "").includes("Component/embedded/"), back: false });
    } else if (ENDS.has(mark)) open.pop();
  }
  return back;
};

const stampedRows = (events: readonly Record<string, unknown>[]): void => {
  for (const window of windows) {
    const [, axis, at, shape] = /^(pages|shapes) (\d+) (?:(.+) )?stamped$/.exec(window.name) ?? [];
    if (at === undefined) continue;
    const size = Number(at);
    const inside = events.filter(
      (event) =>
        typeof event.timestamp === "number" &&
        window.first <= event.timestamp &&
        event.timestamp < window.last,
    );
    const named = new Map<string, Record<string, unknown>[]>();
    for (const event of inside) {
      const name = functionOf(event);
      const bucket = named.get(name);
      if (bucket === undefined) named.set(name, [event]);
      else bucket.push(event);
    }
    for (const [name, runs] of named) {
      if (axis === "shapes" && name.startsWith("ranges:")) continue;
      const targets = runs.map((event) =>
        stamps(event).flatMap(({ mark, rest }) => {
          const target = rest[1];
          return (mark === "embedded-bench-call" || mark === "embedded-bench-step") &&
            target?.includes("Component/") === true
            ? [target]
            : [];
        }),
      );
      const per = (counts: number[]) =>
        Math.round((counts.reduce((a, b) => a + b, 0) / runs.length) * 10) / 10;
      const embedded = targets.map(
        (each, at) =>
          each.filter((target) => target.includes("Component/embedded/")).length +
          called(runs[at] ?? {}),
      );
      const sessions = targets.map(
        (each) => each.filter((target) => target.includes("auth/public/getSession")).length,
      );
      // docs/spec/mutations/admission.yaml, Session
      const asks = SHAPES.find((each) => each.name === shape)?.checked === true ? 1 : 0;
      const read = per(sessions);
      report({
        axis: axis === "pages" ? "crossings" : "shapes",
        size,
        operation: shape === undefined ? name : `crossings: ${shape}: ${name}`,
        counted: {
          runs: runs.length,
          componentCallsPerRun: per(targets.map((each) => each.length)),
          embeddedCallsPerRun: per(embedded),
          embeddedMost: Math.max(...embedded),
          sessionsPerRun: read,
          // A run the stamps never reached counts no crossing, which is no evidence of one.
          unstamped: runs.filter((event) => stamps(event).length === 0).length,
        },
        ...(axis === "shapes" && name === "embedded:push" && read > asks
          ? {
              red: `its pushes read their session ${read} times a call, where their handler asks for its user ${asks} times`,
            }
          : {}),
      });
    }
    if (axis !== "pages") continue;
    const edits = (named.get("pages:editTitle") ?? []).map(split);
    const labels = new Set(edits.flatMap((each) => Object.keys(each)));
    const middle = (values: number[]): number =>
      Math.round((values.sort((a, b) => a - b)[values.length >> 1] ?? 0) * 10) / 10;
    report({
      axis: "crossings",
      size,
      operation: "pages:editTitle split by syscall (p50 ms a run)",
      counted: Object.fromEntries(
        [...labels].map((label) => [label, middle(edits.map((each) => each[label] ?? 0))]),
      ),
    });
  }
};

// ---- axes ------------------------------------------------------------------------------------

const memory = async (at: Device): Promise<number> =>
  Math.round(((await at.ask("memory")).rss ?? 0) / 2 ** 20);

/**
 * One space of `size` pages: seeding each page, a cold device joining it as the sidebar does, a
 * warm reopen, a note created on the device, and a remote title change reaching it.
 */
const pagesAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const id = await space(owner, `Pages ${size}`);
  const filled = values.bulk ? Math.max(0, size - SAMPLES) : 0;
  await fill(id, filled);
  const seeded = await timed(`pages ${size} seed`, () => seedPages(id, size - filled, filled));
  report(
    { axis: "pages", size, operation: "seed pages:create (hosted)", ms: spread(seeded.ms) },
    `pages ${size} seed`,
    seeded.ms.length,
  );
  if (seeded.refused !== undefined) console.log(`pages ${size}: refused at ${seeded.refused}`);

  const cold = device();
  const opened = await timed(`pages ${size} cold`, async () => {
    const start = await cold.start();
    const shown = await Promise.all([
      cold.hold("me", "people:me"),
      cold.hold("spaces", "spaces:list", { paginationOpts: { numItems: PAGE, cursor: null } }),
      cold.hold("space", "spaces:get", { id }),
      SPLITTING
        ? cold.split("pages", "pages:list", { space: id }, PAGE)
        : cold.hold("pages", "pages:list", {
            space: id,
            paginationOpts: { numItems: PAGE, cursor: null },
          }),
    ]);
    return { start, shown };
  });
  report({ axis: "pages", size, operation: "cold store open", ms: spread([opened.start.ms]) });
  report(
    {
      axis: "pages",
      size,
      operation: "cold join: pages:list first answer",
      ms: spread([opened.shown[3]?.ms ?? NaN]),
      counted: { bytes: opened.shown[3]?.bytes ?? 0, rows: opened.shown[3]?.rows ?? 0 },
    },
    `pages ${size} cold`,
  );
  const endCursor = text(
    record(
      await hosted.query("pages:list", {
        space: id,
        paginationOpts: { numItems: PAGE, cursor: null },
      }),
    )?.continueCursor,
  );
  if (endCursor === undefined) throw new Error("pages:list answered no continueCursor");
  // The control's own client, signed in apart: Convex Auth spends a refresh token once.
  const plain = new ConvexClient(backend.url);
  let plainTokens = await passkey.signIn(backend.url, USER);
  plain.setAuth(async ({ forceRefreshToken }) => {
    if (forceRefreshToken)
      plainTokens = (await Passkey.refreshed(backend.url, plainTokens.refresh)) ?? plainTokens;
    return plainTokens.access;
  });
  let listed = "";
  const listing: Array<() => void> = [];
  const shownPlain = (page: unknown): void => {
    listed = JSON.stringify(page);
    for (const each of listing.splice(0)) each();
  };
  // Split, the control holds the list as the device does from the cold join on.
  const plainSplit = SPLITTING
    ? new Split(
        (args, answered) =>
          plain.onUpdate(makeFunctionReference<"query">("pages:list"), args, answered),
        { space: id },
        PAGE,
        () => shownPlain(plainSplit?.page ?? []),
      )
    : undefined;
  const scrolled = await timed(`pages ${size} scroll`, () =>
    cold.ask<{ pages: number[]; bytes: number[]; rows: number }>("scroll", {
      tag: "scroll",
      name: "pages:list",
      args: { space: id },
      numItems: PAGE,
      limit: 6,
    }),
  );
  report(
    {
      axis: "pages",
      size,
      operation: `pages:list next page (${PAGE} rows)`,
      ms: spread(scrolled.pages.slice(1)),
      counted: { pages: scrolled.pages.length, rows: scrolled.rows },
    },
    `pages ${size} scroll`,
    Math.max(1, scrolled.pages.length),
  );
  // The scroll's pages close as a screen scrolled away does, so the device holds what the control
  // holds: the list.
  for (let at = 0; at < scrolled.pages.length; at++)
    await cold.ask("drop", { tag: `scroll#${at}` });
  const level = await timed(`pages ${size} level`, () =>
    cold.hold("level", "pages:children", {
      space: id,
      parent: null,
      paginationOpts: { numItems: PAGE, cursor: null },
    }),
  );
  report(
    {
      axis: "pages",
      size,
      operation: "pages:children top level first answer",
      ms: spread([level.ms]),
      counted: { bytes: level.bytes, rows: level.rows },
    },
    `pages ${size} level`,
  );
  await cold.ask("drop", { tag: "level" });
  await childrenScrolled(cold, id, size, "cold");
  report({
    axis: "pages",
    size,
    operation: "cold join: device memory MiB",
    counted: { rss: await memory(cold) },
  });

  // The device that made the space, which holds its keys, writes; it catches up first.
  const caught = await owner.hold("pages", "pages:list", {
    space: id,
    paginationOpts: { numItems: PAGE, cursor: null },
  });
  await owner.hold("space", "spaces:get", { id });
  report({ axis: "pages", size, operation: "owner catch-up: pages:list", ms: spread([caught.ms]) });
  const creates: number[] = [];
  const shownAfter: number[] = [];
  await timed(`pages ${size} create`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const title = `Fresh ${size}-${at}`;
      const made = await owner.mutate("pages:create", {
        space: id,
        parent: null,
        after: null,
        title,
      });
      creates.push(made.ms);
      // The new row reaching the list the sidebar holds: what a person sees after New page.
      shownAfter.push((await owner.until("pages", text(made.value) ?? title)).ms + made.ms);
    }
    await owner.ask("idle");
  });
  report(
    { axis: "pages", size, operation: "create note on device (call)", ms: spread(creates) },
    `pages ${size} create`,
    SAMPLES,
  );
  report({ axis: "pages", size, operation: "create note shown in list", ms: spread(shownAfter) });
  // A push timed whole, from the device's call to the push answered: one record a push, then
  // twelve called at once.
  const single: number[] = [];
  await timed(`pages ${size} pushed`, async () => {
    for (let at = 0; at < SAMPLES; at++)
      single.push(
        (
          await owner.ask<{ ms: number }>("burst", {
            name: "pages:create",
            list: [{ space: id, parent: null, after: null, title: `Pushed ${size}-${at}` }],
          })
        ).ms,
      );
  });
  report(
    { axis: "pages", size, operation: "create pushed: call to answered", ms: spread(single) },
    `pages ${size} pushed`,
    SAMPLES,
  );
  const bursts: number[] = [];
  await timed(`pages ${size} burst`, async () => {
    for (let at = 0; at < BURSTS; at++)
      bursts.push(
        (
          await owner.ask<{ ms: number }>("burst", {
            name: "pages:create",
            list: Array.from({ length: BURST }, (_, k) => ({
              space: id,
              parent: null,
              after: null,
              title: `Burst ${size}-${at}-${k}`,
            })),
          })
        ).ms,
      );
  });
  report(
    {
      axis: "pages",
      size,
      operation: `${BURST} creates pushed at once: first call to answered`,
      ms: spread(bursts),
    },
    `pages ${size} burst`,
    BURSTS * BURST,
  );
  await owner.ask("release");
  await cold.ask("answers");

  // The control: the device's held first page of pages:list, watched by Convex's own client to the
  // end it had at the cold join, so both rerun the rows every create since added to that page; or,
  // split, the halves it has held since then.
  const unlist =
    plainSplit === undefined
      ? plain.onUpdate(
          makeFunctionReference<"query">("pages:list"),
          { space: id, paginationOpts: { numItems: PAGE, cursor: null, endCursor } },
          shownPlain,
        )
      : () => plainSplit.stop();
  const plainUntil = async (needle: string): Promise<number> => {
    while (!listed.includes(needle)) await new Promise<void>((done) => listing.push(done));
    return performance.now();
  };
  const changes: number[] = [];
  const plainChanges: number[] = [];
  const answered: number[] = [];
  const edits: number[] = [];
  await cold.ask("trace");
  await timed(`pages ${size} remote`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const page = seeded.ids[(at * 7919) % seeded.ids.length] ?? "";
      const needle = `Moved ${size}-${at}`;
      const shown = cold.until("pages", needle);
      const began = performance.now();
      const plainShown = plainUntil(needle);
      await hosted.mutation("pages:editTitle", { space: id, id: page, title: needle });
      edits.push(performance.now() - began);
      const seen = await shown;
      changes.push(performance.now() - began);
      plainChanges.push((await plainShown) - began);
      answered.push(seen.answers);
    }
  });
  writeFileSync(
    join(OUT, `pages-${size}-remote-spans.json`),
    JSON.stringify(await cold.ask("counters"), null, 2),
  );
  if (plainSplit !== undefined)
    console.log(
      `pages ${size} split held: device ${JSON.stringify(record(await cold.ask("read", { tag: "pages" }))?.held)} pages, plain ${plainSplit.held} pages, ${plainSplit.splits} splits`,
    );
  unlist();
  await plain.close();
  report({
    axis: "pages",
    size,
    operation: "remote title change shown (plain Convex control)",
    ms: spread(plainChanges),
  });
  report(
    {
      axis: "pages",
      size,
      operation: "remote title change shown",
      ms: spread(changes),
      counted: { answersPerChange: spread(answered).p50 },
    },
    `pages ${size} remote`,
    SAMPLES,
  );
  report({ axis: "pages", size, operation: "editTitle (hosted call)", ms: spread(edits) });
  await stampedRun(size, id, seeded.ids, cold, owner);
  await cold.ask("close");

  const warm = await timed(`pages ${size} warm`, async () => {
    const start = await cold.start();
    const list = await cold.hold("pages", "pages:list", {
      space: id,
      paginationOpts: { numItems: PAGE, cursor: null },
    });
    return { start, list };
  });
  report({ axis: "pages", size, operation: "warm store open", ms: spread([warm.start.ms]) });
  report(
    {
      axis: "pages",
      size,
      operation: "warm reopen: pages:list first answer",
      ms: spread([warm.list.ms]),
    },
    `pages ${size} warm`,
  );
  await childrenScrolled(cold, id, size, "warm");
  await cold.ask("close");
  const offline = await (async () => {
    const start = await cold.start(false);
    const list = await cold.hold("pages", "pages:list", {
      space: id,
      paginationOpts: { numItems: PAGE, cursor: null },
    });
    return { start, list };
  })();
  report({
    axis: "pages",
    size,
    operation: "offline reopen: pages:list first answer",
    ms: spread([offline.list.ms]),
  });
  await cold.end();
};

/** The text the blocks axis seeds its `at`th block with. */
const paragraph = (at: number): string =>
  `Paragraph ${at}: ${"the quick brown fox jumps over the lazy dog ".repeat(4)}`;

/** Blocks one `samples:appended` transaction writes. */
const APPENDED = 500;

/** The answer of the internal mutation `path`, called with the deployment's admin key. */
const internal = async (path: string, args: object) =>
  record(
    await (
      await fetch(`${backend.url}/api/mutation`, {
        method: "POST",
        headers: { "content-type": "application/json", authorization: `Convex ${backend.key}` },
        body: JSON.stringify({ path, args, format: "json" }),
      })
    ).json(),
  );

/** `count` paragraphs keyed `<prefix><from>` on, through the internal `samples:appended`. */
const appended = async (args: {
  page: string;
  from: number;
  count: number;
  prefix: string;
  text: string;
  under?: string;
}): Promise<void> => {
  const body = await internal("samples:appended", args);
  if (body?.status !== "success") throw new Error(`samples:appended: ${JSON.stringify(body)}`);
};

/**
 * One page of `size` blocks: opening it, scrolling it 64 blocks a page, another writer's edit shown,
 * typing, inserting at its end and pasting into it.
 */
const blocksAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const id = await space(owner, `Blocks ${size}`);
  const page = text(
    await hosted.mutation("pages:create", { space: id, parent: null, after: null, title: "Long" }),
  );
  if (page === undefined) throw new Error("no page");
  const ms: number[] = [];
  let after: string | null = null;
  const keys: string[] = [];
  const bulk = values.bulk ? Math.max(0, size - SAMPLES) : 0;
  const prefix = `${crypto.randomUUID()}-`;
  for (let at = 0; at < bulk; at += APPENDED)
    await appended({
      page,
      from: at,
      count: Math.min(APPENDED, bulk - at),
      prefix,
      text: "the quick brown fox jumps over the lazy dog ".repeat(4),
    });
  for (let at = 0; at < bulk; at++) keys.push(`${prefix}${at}`);
  after = keys.at(-1) ?? null;
  await timed(`blocks ${size} seed`, async () => {
    for (let at = bulk; at < size; at++) {
      const key = crypto.randomUUID();
      const began = performance.now();
      await hosted.mutation("blocks:insert", {
        space: id,
        page,
        parent: null,
        after,
        key,
        type: "paragraph",
        props: {},
        text: paragraph(at),
      });
      ms.push(performance.now() - began);
      after = key;
      keys.push(key);
    }
  });
  report(
    {
      axis: "blocks",
      size,
      operation: "insert at the page's end, blocks:insert (hosted)",
      ms: spread(ms),
    },
    `blocks ${size} seed`,
    size - bulk,
  );

  const reader = device();
  await reader.start();
  await reader.ask("trace");
  // A note's view, as the web editor opens it: each query alone, so one refused names itself, and
  // each also asked of the deployment as plain Convex runs it, so a device-only refusal shows.
  const queries: [string, string, Record<string, Value>][] = [
    ["get", "pages:get", { id: page }],
    ["edited", "pages:edited", { id: page }],
    ...(process.env.SKIP_NEWEST === "1"
      ? []
      : [["newest", "rev:newest", { id: page }] as [string, string, Record<string, Value>]]),
    [
      "first",
      "pages:blocks",
      { id: page, parent: null, paginationOpts: { numItems: 64, cursor: null } },
    ],
  ];
  const open = await timed(`blocks ${size} open`, () =>
    Promise.all(
      queries.map(([tag, name, args]) =>
        reader.hold(tag, name, args).then(
          (answer) => ({ tag, ...answer, error: undefined }),
          (error: unknown) => ({ tag, ms: NaN, bytes: 0, rows: 0, error: String(error) }),
        ),
      ),
    ),
  );
  // Where the device spent the open: the client's spans by name, summed.
  writeFileSync(
    join(OUT, `blocks-${size}-open-spans.json`),
    JSON.stringify(await reader.ask("counters"), null, 2),
  );
  for (const [tag, name, args] of queries) {
    const began = performance.now();
    const deployed = await hosted.query(name, args).then(
      () => undefined,
      (error: unknown) => String(error).slice(0, 200),
    );
    const held = open.find((one) => one.tag === tag);
    report({
      axis: "blocks",
      size,
      operation: `open ${name}: device ${held?.error === undefined ? "answered" : `refused (${held.error.slice(0, 160)})`}; deployment ${deployed === undefined ? "answered" : `refused (${deployed})`}`,
      ms: spread([held?.ms ?? NaN]),
      counted: { deploymentMs: Math.round(performance.now() - began) },
    });
  }
  report(
    {
      axis: "blocks",
      size,
      operation: "note open (every query answered)",
      ms: spread([Math.max(...open.map((one) => one.ms))]),
      counted: { bytes: open.reduce((sum, one) => sum + one.bytes, 0) },
    },
    `blocks ${size} open`,
  );
  const scrolled = await timed(`blocks ${size} scroll`, () =>
    reader.ask<{ pages: number[]; bytes: number[]; rows: number }>("scroll", {
      tag: "scroll",
      name: "pages:blocks",
      args: { id: page, parent: null },
      numItems: 64,
    }),
  );
  report(
    {
      axis: "blocks",
      size,
      operation: "scroll: each next page (64 rows)",
      ms: spread(scrolled.pages.slice(1)),
      counted: { pages: scrolled.pages.length, rows: scrolled.rows },
    },
    `blocks ${size} scroll`,
    scrolled.pages.length,
  );
  report({
    axis: "blocks",
    size,
    operation: "scroll: first page",
    ms: spread(scrolled.pages.slice(0, 1)),
  });
  report({
    axis: "blocks",
    size,
    operation: "scrolled to the end: device memory MiB",
    counted: { rss: await memory(reader) },
  });
  const changes: number[] = [];
  const answered: number[] = [];
  await timed(`blocks ${size} remote`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const needle = `Edited ${size}-${at}`;
      const shown = reader.until("first", needle);
      const began = performance.now();
      await hosted.mutation("blocks:type", {
        space: id,
        block: keys[at] ?? "",
        text: needle,
        base: paragraph(at),
      });
      const seen = await shown;
      changes.push(performance.now() - began);
      answered.push(seen.answers);
    }
  });
  report(
    {
      axis: "blocks",
      size,
      operation: "remote edit shown",
      ms: spread(changes),
      counted: { answersPerChange: spread(answered).p50 },
    },
    `blocks ${size} remote`,
    SAMPLES,
  );
  await reader.end();
  // The editor as the space's maker holds it: the sidebar's spaces, the page and its first 64
  // blocks.
  await Promise.all([
    owner.hold("spaces", "spaces:list", { paginationOpts: { numItems: PAGE, cursor: null } }),
    owner.hold("get", "pages:get", { id: page }),
    owner.hold("first", "pages:blocks", {
      id: page,
      parent: null,
      paginationOpts: { numItems: 64, cursor: null },
    }),
  ]);
  await owner.ask("answers");
  await owner.ask("trace");
  const keystrokes: number[] = [];
  const key = keys[0] ?? "";
  let typed = "";
  await timed(`blocks ${size} keystroke`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const base = typed;
      typed += "abcdefghij"[at % 10];
      keystrokes.push(
        (await owner.mutate("blocks:type", { space: id, block: key, text: typed, base })).ms,
      );
    }
    await owner.ask("idle");
  });
  writeFileSync(
    join(OUT, `blocks-${size}-keystroke-spans.json`),
    JSON.stringify(await owner.ask("counters"), null, 2),
  );
  const answers = await owner.ask("answers");
  const rerenders = Object.values(answers).reduce((sum, count) => sum + count, 0);
  report(
    {
      axis: "blocks",
      size,
      operation: "keystroke on device (call)",
      ms: spread(keystrokes),
      counted: { answersPerKeystroke: Math.round((rerenders / SAMPLES) * 10) / 10 },
    },
    `blocks ${size} keystroke`,
    SAMPLES,
  );
  // A paste of SAMPLES blocks after a block the editor shows, as it inserts a copy: one insert a
  // block, each after the last.
  const paste = await timed(`blocks ${size} paste`, async () => {
    const began = performance.now();
    let previous = keys[32] ?? null;
    for (let at = 0; at < SAMPLES; at++) {
      const pasted = crypto.randomUUID();
      await owner.mutate("blocks:insert", {
        space: id,
        page,
        parent: null,
        after: previous,
        key: pasted,
        type: "paragraph",
        props: {},
        text: `Pasted ${at}`,
      });
      previous = pasted;
    }
    const called = performance.now() - began;
    await owner.ask("idle");
    return called;
  });
  report(
    {
      axis: "blocks",
      size,
      operation: `paste ${SAMPLES} blocks mid-page on device (calls)`,
      ms: spread([paste]),
    },
    `blocks ${size} paste`,
    SAMPLES,
  );
  await owner.ask("release");
  await concurrentInserts(id, page, keys[0] ?? "", keys[1] ?? "", size);
};

/**
 * Two devices of the account, each holding the page, insert one block between the same two blocks
 * at once: each device's run mints its key from the same neighbours, and the deployment's replay of
 * each decides where it lands, as when two devices that wrote offline come back. Red unless both
 * blocks land between those two, with distinct order keys, in one order every device reads alike.
 */
const concurrentInserts = async (
  space: string,
  page: string,
  low: string,
  high: string,
  size: number,
): Promise<void> => {
  const devices = [device(), device()];
  for (const each of devices) {
    await each.start();
    await linked(each);
    await each.hold("space", "spaces:get", { id: space });
    await each.hold("page", "pages:get", { id: page });
    await each.hold("first", "pages:blocks", {
      id: page,
      parent: null,
      paginationOpts: { numItems: 8, cursor: null },
    });
  }
  const made = devices.map((_, at) => `concurrent-${at}-${crypto.randomUUID()}`);
  await Promise.all(
    devices.map((each, at) =>
      each.mutate("blocks:insert", {
        space,
        page,
        parent: null,
        after: low,
        key: made[at] ?? "",
        type: "paragraph",
        props: {},
        text: `Concurrent ${at}`,
      }),
    ),
  );
  for (const each of devices) await each.ask("idle");
  const args = { id: page, parent: null, paginationOpts: { numItems: 8, cursor: null } };
  const listed = (answer: unknown): string[] => {
    const rows = record(answer)?.page;
    return (Array.isArray(rows) ? rows : []).map(
      (row) => `${text(record(row)?.key)}@${text(record(row)?.order)}`,
    );
  };
  const deployed = listed(await hosted.query("pages:blocks", args));
  // A device's page keeps the end its first answer fixed, so it holds the two new rows beyond the
  // first eight a fresh read answers: the order is compared from `low` through `high`.
  const between = (rows: string[]): string =>
    JSON.stringify(
      rows.slice(
        rows.findIndex((row) => row.startsWith(`${low}@`)),
        rows.findIndex((row) => row.startsWith(`${high}@`)) + 1,
      ),
    );
  const read: string[][] = [];
  for (const [at, each] of devices.entries()) {
    await each.hold("settled", "pages:blocks", args).catch((error: unknown) => {
      console.log(
        `concurrent inserts ${size} device ${at} refused: ${String(error).slice(0, 200)}`,
      );
      throw error;
    });
    // A device holds what the deployment committed once its answer brings it, the retried run's
    // key included, so it is read at that answer, never at its own run's before the answer lands.
    await each.ask("agrees", {
      tag: "settled",
      rows: JSON.parse(between(deployed)),
      parallel: true,
    });
    read.push(listed(await each.ask<unknown>("read", { tag: "settled" })));
  }
  const keyed = deployed.map((each) => each.split("@")[0] ?? "");
  const keys = deployed.map((each) => each.split("@")[1] ?? "");
  const inside = keyed.slice(keyed.indexOf(low) + 1, keyed.indexOf(high));
  const distinct = new Set(keys).size === keys.length;
  const placed = inside.length === made.length && made.every((key) => inside.includes(key));
  const alike = read.every((each) => between(each) === between(deployed));
  console.log(`concurrent inserts ${size}: ${JSON.stringify(deployed.slice(0, 4))}`);
  report({
    axis: "blocks",
    size,
    operation: `two devices insert between the same blocks at once: ${placed && distinct && alike ? "distinct keys, one order" : "RED"}`,
    counted: { placed: placed ? 1 : 0, distinct: distinct ? 1 : 0, alike: alike ? 1 : 0 },
  });
  for (const each of devices) await each.end();
};

/** The edited block's most characters on the history axis, the same at every size. */
const LINE = 80;

/** One block edited `size` times beside a 64 KiB body: opening its page, and typing on. */
const historyAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const id = await space(owner, `History ${size}`);
  const page = text(
    await hosted.mutation("pages:create", {
      space: id,
      parent: null,
      after: null,
      title: "Edited",
    }),
  );
  if (page === undefined) throw new Error("no page");
  const body = crypto.randomUUID();
  const large = "All work and no play makes a long body. ".repeat(1600);
  await hosted.mutation("blocks:insert", {
    space: id,
    page,
    parent: null,
    after: null,
    key: body,
    type: "paragraph",
    props: {},
    text: large,
  });
  const key = crypto.randomUUID();
  await hosted.mutation("blocks:insert", {
    space: id,
    page,
    parent: null,
    after: body,
    key,
    type: "paragraph",
    props: {},
    text: "",
  });
  const ms: number[] = [];
  let typed = "";
  await timed(`history ${size} seed`, async () => {
    for (let at = 0; at < size; at++) {
      // A typist's run on one line: append, and every eighth keystroke or at a full line delete
      // back one, so the text stays one size and only its history grows with the axis.
      typed =
        at % 8 === 7 || typed.length >= LINE
          ? typed.slice(0, -1)
          : typed + "etaoin shrdlu"[at % 13];
      const began = performance.now();
      await hosted.mutation("blocks:type", { space: id, block: key, text: typed });
      ms.push(performance.now() - began);
    }
  });
  report(
    { axis: "history", size, operation: "seed blocks:type (hosted)", ms: spread(ms) },
    `history ${size} seed`,
    size,
  );
  // docs/spec/fields/merge.yaml, Floor
  const tenth = Math.max(1, Math.floor(size / 10));
  const [early, late] = [spread(ms.slice(0, tenth)), spread(ms.slice(-tenth))];
  report({
    axis: "history",
    size,
    operation: "blocks:type (hosted), last tenth",
    ms: late,
  });
  console.log(
    `history ${size}: first ${tenth} edits p50 ${early.p50} p99 ${early.p99} ms, last ${tenth} p50 ${late.p50} p99 ${late.p99} ms; a drift with flat counted work is Convex's own cost for a document rewritten many times in a short period, measured by the sync redesign (T-01a2a0bd-8e42-7582-bbac-fd9ca0b8656e) at about 1 ms a call for each document rewritten about a thousand times in a few minutes, mechanism not confirmed`,
  );
  console.log(`history ${size}: space ${id} page ${page} block ${key}`);
  const reader = device();
  await reader.start();
  const open = await timed(`history ${size} open`, async () =>
    Promise.all([
      reader.hold("get", "pages:get", { id: page }),
      reader.hold("first", "pages:blocks", {
        id: page,
        parent: null,
        paginationOpts: { numItems: 64, cursor: null },
      }),
    ]),
  );
  report(
    {
      axis: "history",
      size,
      operation: "note open, long history + 64 KiB body",
      ms: spread([Math.max(...open.map((one) => one.ms))]),
      counted: { bytes: open.reduce((sum, one) => sum + one.bytes, 0) },
    },
    `history ${size} open`,
  );
  report({
    axis: "history",
    size,
    operation: "reader memory MiB",
    counted: { rss: await memory(reader) },
  });
  await reader.end();
  await Promise.all([
    owner.hold("get", "pages:get", { id: page }),
    owner.hold("first", "pages:blocks", {
      id: page,
      parent: null,
      paginationOpts: { numItems: 64, cursor: null },
    }),
  ]);
  const keystrokes: number[] = [];
  await timed(`history ${size} keystroke`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const base = typed;
      typed += "x";
      keystrokes.push(
        (await owner.mutate("blocks:type", { space: id, block: key, text: typed, base })).ms,
      );
    }
    await owner.ask("idle");
  });
  report(
    { axis: "history", size, operation: "keystroke on device (call)", ms: spread(keystrokes) },
    `history ${size} keystroke`,
    SAMPLES,
  );
  await owner.ask("release");
};

/**
 * The deployment's first page of spaces:list as a device opens it, beside the handler as plain
 * Convex runs it: the index ranges Convex counted for each, a space the page lists. Red where the
 * page is refused (docs/spec/runtime/limits/transactions.yaml, Unadded), or spends past
 * {@link PRICED} beyond its handler.
 */
const pageRanges = async (size: number): Promise<void> => {
  const args = { paginationOpts: { numItems: PAGE, cursor: null } };
  const listed = record(await hosted.query("spaces:list", args));
  const spaces = Array.isArray(listed?.page) ? listed.page.length : 0;
  const spent = async (via: string) => {
    const answered = record(await hosted.query("ranges:spent", { name: "spaces:list", args, via }));
    return {
      ranges: typeof answered?.ranges === "number" ? answered.ranges : Number.NaN,
      code: text(answered?.code),
    };
  };
  const handler = await spent("handler");
  const page = await spent("pull");
  const each = (ranges: number): number => Math.round((ranges / Math.max(spaces, 1)) * 100) / 100;
  report({
    axis: "spaces",
    size,
    operation: `deployment: spaces:list page ${page.code ?? "answered"}`,
    counted: {
      spaces,
      pageRanges: page.ranges,
      handlerRanges: handler.ranges,
      pageRangesPerSpace: each(page.ranges),
      handlerRangesPerSpace: each(handler.ranges),
    },
    ...(page.code !== undefined
      ? { red: `the page is refused ${page.code} where plain Convex answers the handler` }
      : page.ranges - handler.ranges > PRICED
        ? {
            red: `the page spends ${page.ranges - handler.ranges} index ranges beyond its handler, past ${PRICED}`,
          }
        : {}),
  });
};

/**
 * The most index ranges a page read spends beyond its handler's run as plain Convex runs it, in
 * one transaction (docs/spec/sync/pages.yaml, Priced): the 4 of the crossing's first component
 * call, the modules its entry reaches past itself, its one read of the stamp's row, and its
 * query's own module and what that imports (Reduced). An import that grows either graph is red here.
 */
const PRICED = 17;

/**
 * The most index ranges each entry a read crosses spends on its first call in a transaction beyond
 * the same query calling none (docs/spec/sync/pages.yaml, Priced): the crossing's 7, Convex's 3
 * initialization reads and one a module `rows` reaches, itself among them, and the entry's own
 * reads. An entry that loads the runtime's chunk spends about 9 more and is red.
 */
const ENTERED = { rooted: 11, lineages: 10, named: 9 };

/** Each entry a read crosses, called once alone in a transaction, red past {@link ENTERED}. */
const enteredRanges = async (size: number, space: string): Promise<void> => {
  const spent = async (entry: "none" | keyof typeof ENTERED): Promise<number> => {
    const ranges: unknown = await hosted.query("ranges:entered", { entry, row: space });
    return typeof ranges === "number" ? ranges : Number.NaN;
  };
  const none = await spent("none");
  const counted: Record<string, number> = { noneRanges: none };
  const over: string[] = [];
  for (const entry of ["rooted", "lineages", "named"] as const) {
    const beyond = (await spent(entry)) - none;
    counted[`${entry}Ranges`] = beyond;
    if (!(beyond <= ENTERED[entry])) over.push(`${entry} ${beyond}, past ${ENTERED[entry]}`);
  }
  report({
    axis: "spaces",
    size,
    operation: "deployment: each entry a read crosses, called alone beside a query calling none",
    counted,
    ...(over.length === 0 ? {} : { red: over.join("; ") }),
  });
};

/** pages:list's page read of `space` beside its handler as plain Convex runs it, each in one
 * transaction, red past {@link PRICED}. */
const readRanges = async (size: number, space: string): Promise<void> => {
  const args = { space, paginationOpts: { numItems: PAGE, cursor: null } };
  const spent = async (via: string): Promise<number> => {
    const answered = record(await hosted.query("ranges:spent", { name: "pages:list", args, via }));
    return typeof answered?.ranges === "number" ? answered.ranges : Number.NaN;
  };
  const handler = await spent("handler");
  const page = await spent("pull");
  report({
    axis: "spaces",
    size,
    operation: "deployment: pages:list page read beside its handler",
    counted: { pageRanges: page, handlerRanges: handler, readRanges: page - handler },
    ...(page - handler <= PRICED
      ? {}
      : {
          red: `the read spends ${page - handler} index ranges beyond its handler, past ${PRICED}`,
        }),
  });
};

/**
 * `space`'s top level scrolled to its end on `held`, as each client's tree scrolls it: each page key is answered once while nothing changes (queries/watches.yaml, Holds), so a
 * key answered again is red.
 */
const childrenScrolled = async (
  held: Device,
  space: string,
  size: number,
  store: string,
): Promise<void> => {
  await held.ask("answers");
  const children = await timed(`pages ${size} ${store} children`, () =>
    held.ask<{ pages: number[]; bytes: number[]; rows: number }>("scroll", {
      tag: "children",
      name: "pages:children",
      args: { space, parent: null },
      numItems: PAGE,
    }),
  );
  await held.ask("idle");
  const perPage = Object.entries(await held.ask<Record<string, number>>("answers")).filter(
    ([tag]) => tag.startsWith("children#"),
  );
  for (const [tag] of perPage) await held.ask("drop", { tag });
  const again = perPage.filter(([, count]) => count > 1);
  if (process.env.ANSWERS === "1")
    console.error(`children ${store} again ${JSON.stringify(again)}`);
  report({
    axis: "pages",
    size,
    operation: `${store}: pages:children scrolled to its end (${PAGE} rows a page)`,
    ms: spread(children.pages.slice(1)),
    counted: {
      pages: children.pages.length,
      rows: children.rows,
      answers: perPage.reduce((sum, [, count]) => sum + count, 0),
      "pages answered again": again.length,
    },
    ...(again.length === 0 ? {} : { red: `${again.length} page keys answered more than once` }),
  });
};

/**
 * The sidebar: every space's top level, held at once, until each shows its first page's title,
 * which opens only under the space's key, read from its verified log (docs/spec/sync/keys.yaml,
 * Rooted). Until then its answer loads (docs/spec/fields/sealed.yaml, Unkeyed), so a space that
 * answers before it is counted unopened.
 */
const opening = (cold: Device, ids: string[], size: number) =>
  timed(`spaces ${size} sidebar`, () =>
    Promise.all(
      ids.map(async (id, at) => {
        const held = await cold.hold(`pages-${at}`, "pages:children", {
          space: id,
          parent: null,
          paginationOpts: { numItems: PAGE, cursor: null },
        });
        const opened = await cold.until(`pages-${at}`, note(0));
        return { ms: held.ms + opened.ms, unopened: opened.answers > 0 };
      }),
    ),
  );

/** The documents spaces:list reads a space it lists as plain Convex runs it: the membership, the
 * space and its name. */
const LISTED = 3;

/**
 * One user in `size` private spaces of --fill pages each: a cold device listing them and every
 * space's top level, each answered with its titles opened, then reopening warm.
 */
const spacesAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const ids: string[] = [];
  await timed(`spaces ${size} seed`, async () => {
    for (let at = 0; at < size; at++) {
      ids.push(await sealed(owner, `Team ${size}-${at}`, Number(values.fill)));
    }
    await owner.ask("idle");
  });
  await owner.ask("release");
  await pageRanges(size);
  await readRanges(size, ids[0] ?? "");
  await enteredRanges(size, ids[0] ?? "");
  const cold = device();
  const start = await cold.start();
  await linked(cold);
  // The join: the list, then every space's top level. The list's window pays for the spaces its
  // first page shows, so the sidebar's per-space work is counted over the whole join.
  const { listed, sidebar } = await timed(`spaces ${size} join`, async () => ({
    listed: await timed(`spaces ${size} list`, () =>
      cold.hold("spaces", "spaces:list", { paginationOpts: { numItems: PAGE, cursor: null } }),
    ),
    sidebar: await opening(cold, ids, size),
  }));
  report(
    {
      axis: "spaces",
      size,
      operation: "cold: spaces:list first answer, a space it lists",
      ms: spread([listed.ms]),
      counted: { bytes: listed.bytes, open: Math.round(start.ms), spaces: listed.rows },
    },
    `spaces ${size} list`,
    listed.rows,
    LISTED,
  );
  const unopened = sidebar.filter((one) => one.unopened).length;
  report(
    {
      axis: "spaces",
      size,
      operation: "join: the list and every space's top level, titles opened",
      ms: spread([Math.max(...sidebar.map((one) => one.ms))]),
      ...(unopened === 0
        ? {}
        : { red: `${unopened} spaces answered their top level before its titles opened` }),
    },
    `spaces ${size} join`,
    size,
  );
  report({
    axis: "spaces",
    size,
    operation: "device memory MiB",
    counted: { rss: await memory(cold) },
  });
  await cold.ask("close");
  const warm = await timed(`spaces ${size} warm`, async () => {
    const start = await cold.start();
    const list = await cold.hold("spaces", "spaces:list", {
      paginationOpts: { numItems: PAGE, cursor: null },
    });
    return { start, list };
  });
  report(
    {
      axis: "spaces",
      size,
      operation: "warm reopen: spaces:list first answer, a space it lists",
      ms: spread([warm.list.ms]),
      counted: { open: Math.round(warm.start.ms), spaces: warm.list.rows },
    },
    `spaces ${size} warm`,
    warm.list.rows,
  );
  await cold.end();
};

/** `size` devices holding one space's list while a hosted writer retitles its pages. */
const devicesAxis = async (size: number): Promise<void> => {
  // Two spaces made and seeded alike: `Devices` for the devices, `Plain` for the plain Convex
  // clients beside them, so each side's warmup, edits and lists are the other's (Control).
  const owner = await writing();
  const id = await space(owner, `Devices ${size}`);
  const control = await space(owner, `Plain ${size}`);
  await owner.ask("release");
  const seeded = await seedPages(id, 200);
  const controlSeeded = await seedPages(control, 200);
  const list = (on: string) => ({ space: on, paginationOpts: { numItems: PAGE, cursor: null } });
  const devices = Array.from({ length: size }, device);
  // One user's simultaneous sign-ins contend on Convex Auth's `sessions` row until its retries
  // run out, so devices sign in one after another, as people's devices do.
  for (const one of devices) await one.start();
  await Promise.all(devices.map((one) => one.hold("pages", "pages:list", list(id))));
  /** Times each of `count` writes, from its call to `shown` on every observer. */
  const observed = async (
    window: string,
    write: (at: number, needle: string) => Promise<unknown>,
    shown: (needle: string) => Promise<unknown>[],
    named: (at: number) => string,
    count = SAMPLES,
  ): Promise<number[]> => {
    const ms: number[] = [];
    await timed(window, async () => {
      for (let at = 0; at < count; at++) {
        const needle = named(at);
        const ended = shown(needle).map((one) => one.then(() => performance.now()));
        const began = performance.now();
        await write(at, needle);
        for (const end of await Promise.all(ended)) ms.push(end - began);
      }
    });
    return ms;
  };
  const deviceShown = (needle: string) => devices.map((one) => one.until("pages", needle));
  // The first change after open, every device showing it before the timed ones: a page's open is
  // its watch (docs/spec/sync/pages.yaml, Watch), so it costs one read of the page a device.
  await observed(
    `devices ${size} first change`,
    (_, title) => hosted.mutation("pages:editTitle", { space: id, id: seeded.ids[0] ?? "", title }),
    deviceShown,
    () => `Settled ${size}`,
    1,
  );
  opened.push(size);
  const remote = (at: number) => `Fan ${size}-${at}`;
  const latencies = await observed(
    `devices ${size} remote`,
    (at, title) =>
      hosted.mutation("pages:editTitle", {
        space: id,
        id: seeded.ids[at % seeded.ids.length] ?? "",
        title,
      }),
    deviceShown,
    remote,
  );
  // A device's own create and retitle, from its call to the deployment's answer shown on every
  // one of the `size` devices: `owner`, which holds the space's key and the list, writes. Each
  // device's core spans in the window, summed, say what one change costs a device.
  await owner.hold("pages", "pages:list", list(id));
  const create = (on: string) => (_: number, title: string) => ({
    space: on,
    parent: null,
    after: null,
    title,
  });
  const edit = (on: string, ids: string[]) => (at: number, title: string) => ({
    space: on,
    id: ids[(at + 1) % ids.length] ?? "",
    title,
  });
  const peer = (named: string) => (at: number) => `Peer ${named} ${size}-${at}`;
  const spans: Record<string, Record<string, Record<string, number>>> = {};
  const peered: Record<string, number[]> = {};
  for (const [named, name, args] of [
    ["create", "pages:create", create(id)],
    ["edit", "pages:editTitle", edit(id, seeded.ids)],
  ] as const) {
    await Promise.all(devices.map((one) => one.ask("trace")));
    peered[named] = await observed(
      `devices ${size} device ${named}`,
      async (at, title) => {
        await owner.mutate(name, args(at, title));
        if (at === SAMPLES - 1) await owner.ask("idle");
      },
      deviceShown,
      peer(named),
    );
    const summed: Record<string, Record<string, number>> = (spans[named] = {});
    for (const each of await Promise.all(
      devices.map((one) => one.ask<Record<string, Record<string, number>>>("counters")),
    ))
      for (const [span, total] of Object.entries(each)) {
        const into = (summed[span] ??= {});
        for (const [key, value] of Object.entries(total))
          into[key] = (into[key] ?? 0) + value / (SAMPLES * size);
      }
  }
  await owner.ask("drop", { tag: "pages" });
  writeFileSync(join(OUT, `devices-${size}-spans.json`), JSON.stringify(spans, null, 2));
  // docs/spec/queries/pagination.yaml, Journal: a device whose socket drops subscribes its page again with the
  // journal Convex handed it, so a page edited past its end meanwhile moves in above and the end
  // stays, as Convex's own client's page does.
  const [one] = devices;
  if (one !== undefined) {
    const ended = (answer: unknown): string | undefined => {
      const page = record(answer)?.page;
      return Array.isArray(page) ? text(record(page.at(-1))?._id) : undefined;
    };
    const end = ended(await one.ask("read", { tag: "pages" }));
    const moved = `Reconnected ${size}`;
    const shown = deviceShown(moved);
    await one.ask("unplug");
    await hosted.mutation("pages:editTitle", {
      space: id,
      id: seeded.ids[seeded.ids.length - 1] ?? "",
      title: moved,
    });
    await one.ask("replug");
    await Promise.all(shown);
    const journals = await one.ask("journals");
    const kept = ended(await one.ask("read", { tag: "pages" }));
    const carried = Array.isArray(journals) && journals.length > 0 && journals.every(Boolean);
    report({
      axis: "devices",
      size,
      operation: "reconnect: the page subscribed again with its journal keeps its end",
      counted: { subscribed: Array.isArray(journals) ? journals.length : 0 },
      ...(carried && kept === end
        ? {}
        : {
            red: `journal ${carried ? "carried" : "not carried"}, end ${kept === end ? "kept" : `moved from ${end} to ${kept}`}`,
          }),
    });
  }
  const rss = await Promise.all(devices.map(memory));
  report({
    axis: "devices",
    size,
    operation: "device memory MiB (max)",
    counted: { rss: Math.max(...rss) },
  });
  // What holding the list costs a device's store: its files' bytes once every change has landed.
  const stored = devices.map((one) =>
    readdirSync(one.store, { recursive: true, encoding: "utf8" }).reduce((sum, file) => {
      const at = statSync(join(one.store, file));
      return at.isFile() ? sum + at.size : sum;
    }, 0),
  );
  report({
    axis: "devices",
    size,
    operation: "device store bytes (max)",
    counted: { bytes: Math.max(...stored) },
  });
  // Convex Auth keeps 100 sessions a user and evicts the least recently refreshed past that, so
  // the devices end their sessions before the `size` plain clients and their writer sign in.
  await Promise.all(devices.map((one) => one.ask("signOut")));
  await Promise.all(devices.map((one) => one.end()));
  // The control: `size` plain Convex clients, each its own session as a device is, holding the
  // same list of `Plain` while a writer of their own, outside the `size`, makes the same changes.
  const signed = async (): Promise<ConvexClient> => {
    let tokens = await passkey.signIn(backend.url, USER);
    const client = new ConvexClient(backend.url);
    client.setAuth(async ({ forceRefreshToken }) => {
      if (forceRefreshToken)
        tokens = (await Passkey.refreshed(backend.url, tokens.refresh)) ?? tokens;
      return tokens.access;
    });
    return client;
  };
  const plains: ((needle: string) => Promise<void>)[] = [];
  const clients: ConvexClient[] = [];
  for (let at = 0; at < size; at++) {
    const client = await signed();
    clients.push(client);
    let held: { kind: "listed"; listed: string } | { kind: "failed"; error: Error } = {
      kind: "listed",
      listed: "",
    };
    const waiting: { done: () => void; failed: (error: Error) => void }[] = [];
    client.onUpdate(
      makeFunctionReference<"query">("pages:list"),
      list(control),
      (page: unknown) => {
        held = { kind: "listed", listed: JSON.stringify(page) };
        for (const each of waiting.splice(0)) each.done();
      },
      (error) => {
        held = { kind: "failed", error };
        for (const each of waiting.splice(0)) each.failed(error);
      },
    );
    const shown = async (needle: string): Promise<void> => {
      for (;;) {
        if (held.kind === "failed") throw held.error;
        if (held.listed.includes(needle)) return;
        await new Promise<void>((done, failed) => waiting.push({ done, failed }));
      }
    };
    await shown(`"page"`);
    plains.push(shown);
  }
  const writer = await signed();
  clients.push(writer);
  const plainWrite =
    (name: string, args: (at: number, title: string) => Record<string, Value>) =>
    (at: number, title: string) =>
      writer.mutation(makeFunctionReference<"mutation">(name), args(at, title));
  const plainShown = (needle: string) => plains.map((shown) => shown(needle));
  await observed(
    `devices ${size} plain first change`,
    plainWrite("pages:editTitle", () => ({
      space: control,
      id: controlSeeded.ids[0] ?? "",
      title: `Settled ${size}`,
    })),
    plainShown,
    () => `Settled ${size}`,
    1,
  );
  const plain = spread(
    await observed(
      `devices ${size} plain`,
      plainWrite("pages:editTitle", (at, title) => ({
        space: control,
        id: controlSeeded.ids[at % controlSeeded.ids.length] ?? "",
        title,
      })),
      plainShown,
      remote,
    ),
  );
  report(
    {
      axis: "devices",
      size,
      operation: "remote change shown on every client, counted a client (plain Convex control)",
      ms: plain,
    },
    `devices ${size} plain`,
    SAMPLES * size,
  );
  const judged = (
    operation: string,
    window: string,
    ours: ReturnType<typeof spread>,
    theirs: ReturnType<typeof spread>,
  ): void => {
    const late = (["p50", "p99"] as const).filter((at) => ours[at] > 2 * theirs[at]);
    report(
      {
        axis: "devices",
        size,
        operation,
        ms: ours,
        ...(late.length === 0
          ? {}
          : {
              red: late
                .map((at) => `${at} ${ours[at]} ms, past twice plain Convex's ${theirs[at]} ms`)
                .join("; "),
            }),
      },
      window,
      SAMPLES * size,
    );
  };
  // The writer holds the list it writes to, as `owner` does through the device's create and edit,
  // so each side reruns `size` lists and one more a change.
  await new Promise<void>((listed, failed) => {
    writer.onUpdate(
      makeFunctionReference<"query">("pages:list"),
      list(control),
      () => listed(),
      failed,
    );
  });
  for (const [named, name, args] of [
    ["create", "pages:create", create(control)],
    ["edit", "pages:editTitle", edit(control, controlSeeded.ids)],
  ] as const) {
    const theirs = spread(
      await observed(
        `devices ${size} plain ${named}`,
        plainWrite(name, args),
        plainShown,
        peer(named),
      ),
    );
    report(
      {
        axis: "devices",
        size,
        operation: `plain: ${named} shown on every peer client, counted a client (control)`,
        ms: theirs,
      },
      `devices ${size} plain ${named}`,
      SAMPLES * size,
    );
    judged(
      `device ${named} shown on every peer device, counted a device`,
      `devices ${size} device ${named}`,
      spread(peered[named] ?? []),
      theirs,
    );
  }
  // Each device pulls the change it is shown, so the work a change grows with the devices by
  // construction; counted a device a change, it is judged on a unit that does not. Its time is
  // judged beside plain Convex's clients at the same size: red past twice theirs.
  judged(
    "remote change shown on every device, counted a device",
    `devices ${size} remote`,
    spread(latencies),
    plain,
  );
  await Promise.all(clients.map((client) => client.close()));
};

/** The browser, signed in as a user of its own whose first device it is, and that user's calls. */
let browsing: { web: Web; hosted: Hosted; passkey: Passkey; user: string } | undefined;
/** The plain control page (`scale/plain`), opened once the first space is measured. */
let plainWeb: Web | undefined;

/**
 * The web list's loaded rows, as its `data-loaded` says (it mounts only those in view,
 * `web/src/rows.tsx`), and its scroller (`web/src/page.tsx`, `SpaceView`).
 */
const ROWS = `Number(document.querySelector(".max-w-3xl.flex-col")?.dataset.loaded ?? 0)`;
const SCROLLER = `document.querySelector(".max-w-3xl.flex-col").parentElement`;
const SIDEBAR = `document.querySelector('[data-sidebar="content"]')`;
/**
 * The control that opens New space, by its accessible name as `find role button` reads it: the
 * sidebar's own before the first space, the home's icon button from then on.
 */
const NEW_SPACE = `[...document.querySelectorAll("button")].some((button) => (button.getAttribute("aria-label") ?? button.textContent ?? "").trim() === "New space")`;

/**
 * A list as `page` shows it: scrolled to its end page by page, each next page's rows timed, then
 * each of `scrollers` scrolled top to bottom and back, every frame timed; `who` heads each row.
 */
const scrolling = async (
  page: Web,
  size: number,
  rows: number,
  who: string,
  scrollers: readonly (readonly [string, string])[],
): Promise<void> => {
  // A batch of pages an eval, each within agent-browser's command timeout.
  const ms: number[] = [];
  const mounted: number[] = [];
  let loaded = 0;
  for (let left = Math.ceil(rows / PAGE) - 1; left > 0; left -= 20) {
    const batch = await page.eval<{ ms: number[]; mounted: number[]; rows: number }>(
      PAGED(SCROLLER, ROWS, Math.min(20, left)),
    );
    ms.push(...batch.ms);
    mounted.push(...batch.mounted);
    loaded = batch.rows;
  }
  const ends = Math.min(10, ms.length);
  report({
    axis: "web",
    size,
    operation: `${who}scroll to the list's end: next ${PAGE} rows rendered`,
    ms: spread(ms),
    counted: {
      pages: ms.length,
      rows: loaded,
      firstStepsMs: spread(ms.slice(0, ends)).p50,
      lastStepsMs: spread(ms.slice(-ends)).p50,
      mountedRowsPerOp: Math.max(0, ...mounted),
    },
  });
  for (const [what, scroller] of scrollers) {
    // Evals of a fixed number of frames, each within agent-browser's command timeout at any height.
    const frames: number[] = [];
    const long: number[] = [];
    let nodes = 0;
    let pass: Pass = "top";
    while (pass !== "ended") {
      const part: { frames: number[]; long: number[]; next: Pass; nodes: number } = await page.eval(
        SCROLL(scroller, 600, 300, pass),
      );
      frames.push(...part.frames);
      long.push(...part.long);
      nodes = part.nodes;
      pass = part.next;
    }
    const heap = await page.heap();
    report({
      axis: "web",
      size,
      operation: `${who}scroll the ${what} top to bottom and back: frame ms`,
      ms: spread(frames),
      counted: {
        frames: frames.length,
        dropped: frames.filter((frame) => frame > 25).length,
        longTasks: long.length,
        longestTask: Math.round(Math.max(0, ...long)),
        domNodes: nodes,
        heapMiB: Math.round(heap.page / 2 ** 20),
        workerHeapMiB: Math.round(heap.workers / 2 ** 20),
      },
    });
  }
};

/**
 * One space of `size` pages in the web demo: its list shown on a reload, paged by scrolling to its
 * end, scrolled top to bottom and back (the list and the sidebar's tree), a remote retitle
 * landing, and New page pressed.
 */
const webAxis = async (size: number): Promise<void> => {
  try {
    await webSize(size);
  } catch (error) {
    // A failed size closes its previews, each port freed once its server closes, so the next size
    // opens its own on the same ports.
    await browsing?.web.close();
    await browsing?.hosted.close();
    await plainWeb?.close();
    browsing = undefined;
    plainWeb = undefined;
    throw error;
  }
};

const webSize = async (size: number): Promise<void> => {
  if (browsing === undefined) {
    const web = await Web.open(ROOT, backend.url, keyFile, 5173);
    try {
      // A browser opened after a failed size is a new device; a user of its own is not waiting to
      // be added by the last one's device (sync/keys.yaml).
      const user = `web-${size}`;
      const passkey = new Passkey(join(scratch, `${user}.passkey`), ORIGIN);
      const signed = await passkey.signIn(backend.url, user);
      await web.signIn(backend.url, signed.access, signed.refresh);
      await web.until(NEW_SPACE);
      // Its own session: Convex Auth spends a refresh token once, and the page refreshes its own.
      browsing = {
        web,
        hosted: new Hosted(await passkey.signIn(backend.url, user)),
        passkey,
        user,
      };
    } catch (error) {
      await web.close();
      throw error;
    }
  }
  const { web, hosted: writer } = browsing;
  const name = `Web ${size}`;
  await web.cli("open", `${web.origin}/`);
  await web.until(NEW_SPACE);
  await web.cli("find", "role", "button", "click", "--name", "New space");
  await web.until(`document.querySelector("#space-name") !== null`);
  await web.cli("fill", "#space-name", name);
  await web.cli("find", "role", "button", "click", "--name", "Create space");
  const id = await madeSpace(writer, name);
  await rooted(id, "keyless");
  const filled = values.bulk ? Math.max(0, size - SAMPLES) : 0;
  // Plain Convex holds the same list while the space grows, as the demo's tab does.
  const plain = await plainOpen(browsing);
  await plain.cli(
    "open",
    `${plain.origin}/?convex=${encodeURIComponent(backend.url)}#/space/${encodeURIComponent(id)}`,
  );
  await plain.cli("reload");
  await timed(`web ${size} grow`, () => fill(id, filled));
  const seeded = await timed(`web ${size} grow`, () =>
    seedPages(id, size - filled, filled, writer),
  );
  if (seeded.refused !== undefined) console.log(`web ${size}: refused at ${seeded.refused}`);
  const rows = filled + seeded.ids.length;
  const route = `#/space/${encodeURIComponent(id)}`;
  // Each load is a reload of a tab that holds the space: a warm store, as a person's open laptop.
  const shown: number[] = [];
  const listed: number[] = [];
  for (let at = 0; at < 5; at++) {
    await web.cli("open", `${web.origin}/${route}`);
    await web.cli("reload");
    const first = await web.eval<{ rows: number; spaces: number }>(
      FIRST(ROWS, Math.min(rows, PAGE), `${SIDEBAR}?.innerText.includes(${JSON.stringify(name)})`),
    );
    shown.push(first.rows);
    listed.push(first.spaces);
  }
  report({
    axis: "web",
    size,
    operation: "reload: every row of the space list rendered (ms since navigation)",
    ms: spread(shown),
  });
  report({
    axis: "web",
    size,
    operation: "reload: the sidebar's spaces list shows the space (ms since navigation)",
    ms: spread(listed),
  });
  await scrolling(web, size, rows, "", [
    ["list", SCROLLER],
    ["sidebar", SIDEBAR],
  ]);
  await plainList(size, route, rows);
  const remote: number[] = [];
  const records: number[] = [];
  await timed(`web ${size} remote`, async () => {
    for (let at = 0; at < SAMPLES; at++) {
      const needle = `Retitled ${size}-${at}`;
      const watching = web.eval<{ ms: number; records: number }>(
        MUTATIONS(`document.body.innerText.includes(${JSON.stringify(needle)})`),
      );
      await new Promise((resolve) => setTimeout(resolve, 100));
      const began = performance.now();
      await writer.mutation("pages:editTitle", {
        space: id,
        id: seeded.ids[(at * 7919) % seeded.ids.length] ?? "",
        title: needle,
      });
      const seen = await watching;
      remote.push(performance.now() - began);
      records.push(seen.records);
    }
  });
  report(
    {
      axis: "web",
      size,
      operation: "remote retitle rendered in the list",
      ms: spread(remote),
      counted: { domMutationsPerChange: spread(records).p50 },
    },
    `web ${size} remote`,
    SAMPLES,
  );
  if (process.env.WEB_LISTS === "1") return;
  // The device's creates are timed against the deployment alone: plain's list, held beside it to
  // be compared while the space grows, would rerun on each create and load the same backend.
  await plain.cli("open", "about:blank");
  const created: number[] = [];
  await timed(`web ${size} create`, async () => {
    for (let at = 0; at < Math.min(SAMPLES, 20); at++) {
      await web.eval(`(location.hash = ${JSON.stringify(route)}, true)`);
      await web.until(`${ROWS} >= ${Math.min(rows + at, PAGE)}`);
      created.push(
        await web.eval<number>(`new Promise((resolve) => {
          const button = [...document.querySelectorAll("button")].find((each) => each.innerText.trim() === "New page");
          const began = performance.now();
          button.click();
          const check = () => location.hash.startsWith("#/page/") && document.querySelector('[contenteditable="true"], textarea, input[aria-label*="itle"]')
            ? resolve(performance.now() - began)
            : requestAnimationFrame(check);
          check();
        })`),
      );
    }
  });
  report(
    { axis: "web", size, operation: "New page pressed until its page shows", ms: spread(created) },
    `web ${size} create`,
    created.length,
  );
  if (size === 300) {
    await writer.mutation("pages:create", {
      space: id,
      parent: seeded.ids[seeded.ids.length - 1] ?? null,
      after: null,
      title: "A page inside",
    });
    await web.eval(`(location.hash = ${JSON.stringify(route)}, true)`);
    await web.until(`${ROWS} >= ${PAGE}`);
    await web.cli("find", "role", "button", "click", "--name", "Show pages inside");
    await web.until(`document.body.innerText.includes("A page inside")`);
    await web.cli("screenshot", join(OUT, "web-space.png"));
    await web.eval(`(${SCROLLER}.scrollTop = ${SCROLLER}.scrollHeight, true)`);
    await web.cli("screenshot", join(OUT, "web-space-end.png"));
  }
  const heap = await web.heap();
  const nodes = await web.eval<number>(`document.getElementsByTagName("*").length`);
  report({
    axis: "web",
    size,
    operation: "tab memory",
    counted: {
      heapMiB: Math.round(heap.page / 2 ** 20),
      workerHeapMiB: Math.round(heap.workers / 2 ** 20),
      domNodes: nodes,
    },
  });
};

/**
 * Plain Convex beside the web demo's list: the same space's pages through `plain:list` and
 * Convex's own `usePaginatedQuery` (`scale/plain`), shown on a reload, paged and scrolled as the
 * demo's list is.
 */
/** The plain page, signed in afresh: it holds its token and never refreshes it. */
const plainOpen = async ({ passkey, user }: { passkey: Passkey; user: string }): Promise<Web> => {
  plainWeb ??= await Web.open(
    ROOT,
    backend.url,
    keyFile,
    5174,
    join(ROOT, "packages/embedded/bench/scale/plain"),
  );
  const signed = await passkey.signIn(backend.url, user);
  await plainWeb.signIn(backend.url, signed.access, signed.refresh);
  return plainWeb;
};

const plainList = async (size: number, route: string, rows: number): Promise<void> => {
  if (browsing === undefined) return;
  const plain = await plainOpen(browsing);
  const shown: number[] = [];
  for (let at = 0; at < 5; at++) {
    await plain.cli("open", `${plain.origin}/?convex=${encodeURIComponent(backend.url)}${route}`);
    await plain.cli("reload");
    shown.push(await plain.until(`${ROWS} >= ${Math.min(rows, PAGE)}`));
  }
  report({
    axis: "web",
    size,
    operation: "plain: reload, every row of the list rendered (ms since navigation)",
    ms: spread(shown),
  });
  await scrolling(plain, size, rows, "plain: ", [["list", SCROLLER]]);
};

/**
 * `size` rounds of a page a hosted call made, held by the device that made its space at once:
 * every answer is the page or loading, never a refusal the deployment would not give.
 */
const freshAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const refused: string[] = [];
  for (let at = 0; at < size; at++) {
    const id = await space(owner, `Fresh ${size}-${at}`);
    const page = text(
      await hosted.mutation("pages:create", { space: id, parent: null, after: null, title: "F" }),
    );
    if (page === undefined) throw new Error("no page");
    const idle = Number(process.env.FRESH_IDLE ?? 0);
    if (idle > 0) {
      await owner.ask("trace");
      console.log(`fresh state before: ${JSON.stringify(await owner.ask("state"))}`);
      const stalled = process.env.FRESH_STALL === "1";
      if (stalled) await owner.ask("stall", { stalled: true });
      await new Promise((resolve) => setTimeout(resolve, idle));
      if (stalled) await owner.ask("stall", { stalled: false });
      console.log(`fresh state after: ${JSON.stringify(await owner.ask("state"))}`);
      const spans = await owner.ask<Record<string, Record<string, number>>>("counters");
      console.log(
        `fresh idle spans: ${JSON.stringify(Object.fromEntries(Object.entries(spans).filter(([name]) => name.startsWith("remote.") && !name.startsWith("remote.tick"))))} tick ${JSON.stringify(spans["remote.tick"] ?? {})}`,
      );
    }
    const held = await Promise.allSettled([
      owner.hold(`get-${at}`, "pages:get", { id: page }),
      owner.hold(`first-${at}`, "pages:blocks", {
        id: page,
        parent: null,
        paginationOpts: { numItems: 64, cursor: null },
      }),
    ]);
    if (idle > 0) {
      console.log(`fresh state held: ${JSON.stringify(await owner.ask("state"))}`);
      console.log(`fresh held: ${JSON.stringify(held)}`);
    }
    for (const one of held)
      if (one.status === "rejected") {
        refused.push(`${String(one.reason).slice(0, 200)} space ${id} page ${page}`);
        console.log(`fresh ${size} round ${at}: ${refused.at(-1)}`);
      }
  }
  for (const one of refused) console.log(`fresh ${size}: ${one}`);
  report({ axis: "fresh", size, operation: "refused holds", counted: { refused: refused.length } });
  await owner.ask("release");
};

/**
 * The core's live bytes a listed row while a linked device scrolls a shared space of `size` pages
 * 50 rows a page, `HEAP_DEEP` pages (default 50) between reads of the counting allocator: on an
 * addon built with `--features heap` and named by `CONVEX_EMBEDDED_NATIVE`. `HEAP_LINKED=0` scrolls
 * on a device the account never added.
 */
const heapAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const id = await space(owner, `Heap ${size}`);
  await fill(id, size);
  const reader = device();
  await reader.start();
  if (process.env.HEAP_LINKED !== "0") await linked(reader);
  await reader.hold("space", "spaces:get", { id });
  await reader.ask("idle");
  const live = async (): Promise<number> => (await reader.ask("heap")).live ?? 0;
  const base = await live();
  const chunk = Number(process.env.HEAP_DEEP ?? "50");
  let cursor: string | null = null;
  let rows = 0;
  let first = 0;
  let last = base;
  const window = `heap ${size} scroll`;
  await timed(window, async () => {
    for (;;) {
      const scrolled = await reader.ask<{ rows: number; cursor: string | null }>("scroll", {
        tag: "pages",
        name: "pages:children",
        args: { space: id, parent: null },
        numItems: 50,
        limit: chunk,
        from: cursor,
        first,
      });
      await reader.ask("idle");
      first += chunk;
      rows += scrolled.rows;
      const now = await live();
      console.log(
        `heap ${size} rows ${rows} live ${now} perRow ${Math.round((now - base) / Math.max(1, rows))} perRowChunk ${Math.round((now - last) / Math.max(1, scrolled.rows))} rss ${await memory(reader)}`,
      );
      last = now;
      cursor = scrolled.cursor;
      if (cursor === null || scrolled.rows === 0 || rows >= size) break;
    }
  });
  report(
    {
      axis: "heap",
      size,
      operation: "scroll pages:children (linked)",
      counted: { liveBytesPerRow: Math.round((last - base) / Math.max(1, rows)), rows },
    },
    window,
    rows,
  );
  await reader.ask("release");
};

/**
 * One writer's `size` one-insert calls, each pushed before the next, all inside Convex's index
 * retention (`INDEX_RETENTION_DELAY`, 4 minutes), so an index entry a push rewrites stays behind it
 * as a tombstone every later read of that index walks; then `size` more, each after a forwarded
 * call, an edit of a row only the deployment holds (docs/spec/fields/disclosure.yaml, Withheld),
 * whose receipt the next push retires (docs/spec/storage/outbox.md, Twice). Each phase's first and
 * last {@link SAMPLES} calls are timed apart ({@link pushedRows}): a push costs what it touches
 * (principles.Cost), never what the writer pushed before it.
 */
const pushedAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  await owner.hold("keys", "_embedded/keys:state");
  await owner.until("keys", '"kind":"unlocked"');
  await owner.ask("drop", { tag: "keys" });
  const call = async (at: number) =>
    await owner.ask("burst", {
      name: "shapes:write",
      list: [
        {
          group: `pushed ${size}`,
          reads: 0,
          inserts: 1,
          fields: 0,
          body: shapedBody(`${at}`, 100),
        },
      ],
    });
  await timed(`pushed ${size} first`, async () => {
    for (let at = 0; at < SAMPLES; at++) await call(at);
  });
  await timed(`pushed ${size} between`, async () => {
    for (let at = SAMPLES; at < size - SAMPLES; at++) await call(at);
  });
  await timed(`pushed ${size} last`, async () => {
    for (let at = Math.max(SAMPLES, size - SAMPLES); at < size; at++) await call(at);
  });
  const hosted = await internal("shapes:write", {
    group: `forwarded ${size}`,
    reads: 0,
    inserts: 1,
    fields: 0,
    body: "hosted",
  });
  const [id] = Array.isArray(hosted?.value) ? hosted.value : [];
  if (typeof id !== "string") throw new Error(`shapes:write: ${JSON.stringify(hosted)}`);
  const forwarded = async (at: number) => {
    await owner.mutate("shapes:write", {
      group: `forwarded ${size}`,
      reads: 0,
      inserts: 0,
      fields: 0,
      body: `${at}`,
      edit: { id, field: "body" },
    });
    await call(size + at);
  };
  await timed(`forwarded ${size} first`, async () => {
    for (let at = 0; at < SAMPLES; at++) await forwarded(at);
  });
  await timed(`forwarded ${size} between`, async () => {
    for (let at = SAMPLES; at < size - SAMPLES; at++) await forwarded(at);
  });
  await timed(`forwarded ${size} last`, async () => {
    for (let at = Math.max(SAMPLES, size - SAMPLES); at < size; at++) await forwarded(at);
  });
};

/** Each pushed size's median push in its last calls less in its first, none where faster: grown, it
 * is red; a window untimed or holding fewer than its calls is unsampled. */
const pushedRows = (events: readonly Record<string, unknown>[]): void => {
  const median = (name: string): number | string => {
    const window = windows.find((one) => one.name === name);
    if (window === undefined) return `its window ${name} was never timed`;
    const ms = events
      .filter(
        (event) =>
          functionOf(event) === "embedded:push" &&
          !event.occInfo &&
          typeof event.timestamp === "number" &&
          window.first <= event.timestamp &&
          event.timestamp <= window.last,
      )
      .map((event) => Number(event.executionTime) * 1000)
      .sort((a, b) => a - b);
    if (ms.length < SAMPLES) return `its window ${name} holds ${ms.length} of ${SAMPLES} pushes`;
    return ms[Math.floor(ms.length / 2)] ?? 0;
  };
  for (const [phase, operation] of [
    ["pushed", "a writer's push past its first, its exec ms beyond theirs"],
    ["forwarded", "a writer's push past its first forwards, its exec ms beyond theirs"],
  ] as const)
    for (const size of sizes(values.pushed)) {
      const first = median(`${phase} ${size} first`);
      const last = median(`${phase} ${size} last`);
      if (typeof first === "string") {
        rows.push({ axis: "pushed", size, operation, unsampled: first });
        continue;
      }
      if (typeof last === "string") {
        rows.push({ axis: "pushed", size, operation, unsampled: last });
        continue;
      }
      report({
        axis: "pushed",
        size,
        operation,
        counted: { laterMsPerOp: Math.max(0, Math.round((last - first) * 10) / 10) },
      });
    }
};

/** Each absorb size's merge: refused, with Convex's message, or applied. */
const absorbed: { size: number; refused: string | undefined }[] = [];

/**
 * A block with `size` children merged into its sibling by `blocks:merge`, one write a child, and
 * the same walk as plain Convex runs it (`plain:absorb`) over a page seeded alike. Red where the
 * merge is refused: a merge inside Convex's per-transaction limits (1 s of execution among them)
 * applies, as plain Convex's does; the rows are read from the function log ({@link absorbedRows}).
 */
const absorbAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  const seeded = async (title: string): Promise<{ kept: string; taken: string }> => {
    const id = await space(owner, `${title} ${size}`);
    const page = text(
      await hosted.mutation("pages:create", { space: id, parent: null, after: null, title }),
    );
    if (page === undefined) throw new Error("no page");
    const [kept, taken] = [crypto.randomUUID(), crypto.randomUUID()];
    for (const [key, after] of [
      [kept, null],
      [taken, kept],
    ] as const)
      await hosted.mutation("blocks:insert", {
        space: id,
        page,
        parent: null,
        after,
        key,
        type: "paragraph",
        props: {},
        text: key,
      });
    const prefix = `${crypto.randomUUID()}-`;
    for (let at = 0; at < size; at += APPENDED)
      await appended({
        page,
        from: at,
        count: Math.min(APPENDED, size - at),
        prefix,
        text: "child",
        under: taken,
      });
    return { kept, taken };
  };
  const [demo, plain] = [await seeded("Absorb"), await seeded("Plain absorb")];
  const over = await internal("samples:oversized", { key: demo.kept });
  const refusal = record(over?.errorData);
  report({
    axis: "absorb",
    size,
    operation: "a hosted patch past 1 MiB answers limitExceeded in Convex's text",
    counted: { refused: over?.status === "error" ? 1 : 0 },
    ...(refusal?.code === "EMBEDDED_INADMISSIBLE" &&
    refusal.refusal === "limitExceeded" &&
    text(refusal.message)?.startsWith("Value is too large (") === true
      ? {}
      : { red: `answered ${JSON.stringify(over).slice(0, 300)}` }),
  });
  const typed = {
    long: "limitExceeded",
    dollar: "EMBEDDED_INVALID_ARGUMENT",
    posed: "EMBEDDED_INVALID_ARGUMENT",
    ascii: "EMBEDDED_INVALID_ARGUMENT",
    array: "limitExceeded",
    nested: "limitExceeded",
  } as const;
  const untyped: string[] = [];
  for (const [kind, expected] of Object.entries(typed)) {
    const answer = await internal("samples:malformed", { key: demo.kept, kind });
    const data = record(answer?.errorData);
    if ((data?.refusal ?? data?.code) !== expected)
      untyped.push(`${kind}: ${JSON.stringify(answer).slice(0, 240)}`);
  }
  report({
    axis: "absorb",
    size,
    operation: "a handler-built value past Convex's value rules answers its typed code",
    counted: { untyped: untyped.length },
    ...(untyped.length === 0 ? {} : { red: untyped.join("; ") }),
  });
  const away = await space(owner, `Round trip ${size}`);
  const before = JSON.stringify(await hosted.query("plain:placed", { key: demo.kept }));
  const moved = await internal("samples:roundTrip", { key: demo.kept, into: away });
  const after = JSON.stringify(await hosted.query("plain:placed", { key: demo.kept }));
  report({
    axis: "absorb",
    size,
    operation: "a run that moves a block to another space and back keeps its placement",
    counted: { same: before === after ? 1 : 0 },
    ...(moved?.status !== "success"
      ? { red: `samples:roundTrip: ${JSON.stringify(moved)}` }
      : before === after
        ? {}
        : { red: `the block's placement was ${before}, and ${after} after the round trip` }),
  });
  let refused: string | undefined;
  await timed(`absorb ${size}`, async () => {
    try {
      await hosted.mutation("blocks:merge", { block: demo.taken, into: demo.kept });
    } catch (error) {
      refused = String(error).replace(/\s+/g, " ");
    }
  });
  let convex: string | undefined;
  await timed(`absorb ${size} plain`, async () => {
    try {
      await hosted.mutation("plain:absorb", { block: plain.taken, into: plain.kept });
    } catch (error) {
      convex = String(error).replace(/\s+/g, " ");
    }
  });
  absorbed.push({ size, refused });
  const worded = (error: string | undefined) =>
    /Too many [^.]*\(limit: [^)]*\)/.exec(error ?? "")?.[0];
  if (worded(convex) !== undefined)
    report({
      axis: "absorb",
      size,
      operation: "a merge past a Convex limit is refused in the text plain Convex's walk is",
      counted: { same: worded(refused) === worded(convex) ? 1 : 0 },
      ...(worded(refused) === worded(convex)
        ? {}
        : {
            red: `refused ${JSON.stringify(worded(refused))}, where Convex refuses ${JSON.stringify(worded(convex))}`,
          }),
    });
};

/** The devices axis's sizes, each with its first change after open timed. */
const opened: number[] = [];

/** Each devices size's first change after open: the page reads a device, red above one. */
const openedRows = (events: readonly Record<string, unknown>[]): void => {
  for (const size of opened) {
    const found = windows.find((one) => one.name === `devices ${size} first change`);
    if (found === undefined) continue;
    const runs = events.filter(
      (each) =>
        text(each.identifier) === "_embedded/read/pages:list" &&
        typeof each.timestamp === "number" &&
        found.first <= each.timestamp &&
        each.timestamp < found.last,
    );
    // Devices of one account send the same read, so Convex's query cache may answer one with
    // another's result: that run reads nothing and is no read of the page.
    const cached = runs.filter((each) => each.cachedResult === true).length;
    const reads = runs.length - cached;
    const perDevice = Math.round((reads / size) * 100) / 100;
    report({
      axis: "devices",
      size,
      operation: "first change after open: page reads a device",
      counted: { reads, cached, perDevice },
      ...(perDevice > 1
        ? { red: `${perDevice} reads a device, where its open is its one watch` }
        : {}),
    });
  }
};

/** Each absorb size's row: each side's user time a child and documents read, from `events`; red
 * where the merge is refused, or where its user time a child is above twice plain Convex's
 * (docs/spec/principles.yaml, Cost). */
const absorbedRows = (events: readonly Record<string, unknown>[]): void => {
  for (const { size, refused } of absorbed) {
    const run = (window: string, name: string) => {
      const found = windows.find((one) => one.name === window);
      const event = events.find(
        (each) =>
          text(each.identifier) === name &&
          typeof each.timestamp === "number" &&
          found !== undefined &&
          found.first <= each.timestamp &&
          each.timestamp <= found.last + 5,
      );
      const usage = record(event?.usageStats);
      return {
        user: Number(event?.userExecutionTime),
        reads: Number(usage?.databaseReadDocuments),
      };
    };
    const [merge, plain] = [
      run(`absorb ${size}`, "blocks:merge"),
      run(`absorb ${size} plain`, "plain:absorb"),
    ];
    const perChild = (seconds: number): number => Math.round((seconds * 1e6) / size) / 1000;
    const sampled = Number.isFinite(merge.user) && Number.isFinite(plain.user);
    report({
      axis: "absorb",
      size,
      operation: "blocks:merge inside Convex's 1 s, beside plain Convex's walk",
      counted: {
        userMsPerChild: perChild(merge.user),
        plainUserMsPerChild: perChild(plain.user),
        docsRead: merge.reads,
        plainDocsRead: plain.reads,
      },
      ...(refused === undefined
        ? {}
        : {
            red: `refused after ${merge.user} s of user time and ${merge.reads} reads (${refused.slice(0, 300)}), where plain Convex's walk ran in ${plain.user} s`,
          }),
      ...(refused !== undefined
        ? {}
        : !sampled
          ? { unsampled: "the function log holds no user time for blocks:merge or plain:absorb" }
          : merge.user > 2 * plain.user
            ? {
                red: `${perChild(merge.user)} ms of user time a child, above twice plain Convex's ${perChild(plain.user)} ms`,
              }
            : {}),
    });
  }
};

// ---- shapes ----------------------------------------------------------------------------------

/**
 * A shape of the synthetic app (`shapes.ts`, `twins.ts`), named by `key` for `--shapes`: a write,
 * called `records` times at once by each of `writers` clients, that reads `reads` rows, patches the
 * seeded row's `edit` field and inserts `inserts` rows of a `bytes`-long body with `fields`
 * collaborative texts, each call waiting first for the deployment's scheduled jobs to have run
 * where `idle`; or a read of a 100-row page or of one row.
 */
interface Shape {
  key: string;
  name: string;
  write?: {
    reads?: number;
    inserts?: number;
    fields?: number;
    bytes?: number;
    edit?: "body" | "f0";
    records?: number;
    writers?: number;
    idle?: boolean;
  };
  read?: "page" | "rerun" | "get";
  /** The rows it reads hold no collaborative text, so its read needs nothing of the component
   * (docs/spec/sync/pages.yaml, Sealed). */
  bare?: true;
  /** How many rows of its page hold a text nobody edited since its insert, which carries no version
   * entry (docs/spec/fields/merge.yaml, Versioned); every row where absent. */
  unedited?: number;
  /** A plain Convex mutation inserted its rows, on every arm. */
  outside?: true;
  /** Its handler reads its caller's user first, on every arm: the shapes a report of an app's cost quotes. */
  checked?: true;
  /** `writers` writers each typing its own mark into its own paragraph of one text, at once or
   * each `gap` ms after the one before it, on the text its own client showed it last. The gap that
   * meets a landing moves with the machine's speed; `core raced writer` meets it at every speed.
   * `first`: each round is the first typing in a new text, the second writer's once the first
   * letter's page reached his device, one turn of its event loop later than the round before. */
  typed?: { writers: number; gap?: number; first?: true };
  /**
   * One writer typing into one text every `every` ms, waiting on no answer, each keystroke the
   * text its own client shows with one mark more, as a controlled input writes it; `lag`: its
   * device's ms each way from the deployment, where it is some way from it; `beside`: another
   * writer, beside the deployment, types into another paragraph every `beside` ms.
   */
  typing?: { every: number; lag?: number; beside?: number };
  /**
   * One writer beside the deployment typing into one text every `every` ms without a pause, and a
   * reader of it `lag` ms each way from the deployment, who `wrote` into it before the typing or
   * never did.
   */
  reading?: { every: number; lag: number; wrote: boolean };
}
const SHAPES: readonly Shape[] = [
  { key: "insert", name: "one insert", write: { inserts: 1 } },
  {
    key: "insertChecked",
    name: "one insert, its handler checking its user",
    write: { inserts: 1 },
    checked: true,
  },
  { key: "inserts4", name: "4 inserts", write: { inserts: 4 } },
  { key: "inserts20", name: "20 inserts", write: { inserts: 20 } },
  { key: "calls8", name: "8 one-insert calls at once", write: { inserts: 1, records: 8 } },
  { key: "readpatch", name: "10 reads and a patch", write: { reads: 10, edit: "body" } },
  { key: "body10k", name: "one insert of a 10 KB body", write: { inserts: 1, bytes: 10_000 } },
  { key: "field1", name: "one insert of 1 collaborative field", write: { inserts: 1, fields: 1 } },
  {
    key: "fields5",
    name: "one insert of 5 collaborative fields",
    write: { inserts: 1, fields: 5 },
  },
  { key: "edit", name: "one collaborative text edit", write: { edit: "f0" } },
  {
    key: "editChecked",
    name: "one collaborative text edit, its handler checking its user",
    write: { edit: "f0" },
    checked: true,
  },
  {
    key: "editIdle",
    name: "one collaborative text edit with no job pending",
    write: { edit: "f0", idle: true },
  },
  {
    key: "editTwo",
    name: "two writers editing one collaborative field at once",
    write: { edit: "f0", writers: 2 },
  },
  {
    key: "typeTwo",
    name: "two writers typing into different paragraphs of one text at once",
    typed: { writers: 2 },
  },
  ...[25, 35, 50, 75].map((gap) => ({
    key: `typeTwo${gap}`,
    name: `two writers typing into different paragraphs of one text, ${gap} ms apart`,
    typed: { writers: 2, gap },
  })),
  {
    key: "typeFirst",
    name: "a second writer typing in a new text as another's first letter reaches his device",
    typed: { writers: 2, first: true },
  },
  { key: "typeLone20", name: "one writer typing into one text every 50 ms", typing: { every: 50 } },
  {
    key: "typeLag5",
    name: "one writer typing into one text every 200 ms, 40 ms each way from the deployment",
    typing: { every: 200, lag: 40 },
  },
  {
    key: "typeLag10",
    name: "one writer typing into one text every 100 ms, 40 ms each way from the deployment",
    typing: { every: 100, lag: 40 },
  },
  {
    key: "typeLag20",
    name: "one writer typing into one text every 50 ms, 40 ms each way from the deployment",
    typing: { every: 50, lag: 40 },
  },
  ...[100, 50].map((every) => ({
    key: `typeBeside${1000 / every}`,
    name: `one writer typing into one text every ${every} ms, 40 ms each way from the deployment, beside another typing into it every 250 ms`,
    typing: { every, lag: 40, beside: 250 },
  })),
  ...[40, 60, 100].flatMap((lag) => [
    {
      key: `readTyped${lag}`,
      name: `a reader ${lag} ms each way from the deployment of one text typed in every 100 ms`,
      reading: { every: 100, lag, wrote: false },
    },
    {
      key: `rereadTyped${lag}`,
      name: `a reader ${lag} ms each way from the deployment of one text he wrote in, typed in every 100 ms`,
      reading: { every: 100, lag, wrote: true },
    },
  ]),
  { key: "pageOpen", name: "100-row page opened", read: "page" },
  { key: "pageRerun", name: "100-row page rerun after a one-row change", read: "rerun" },
  { key: "get", name: "point read by id", read: "get" },
  {
    key: "pageOpenMixed",
    name: "100-row page opened, half its texts edited since their insert",
    read: "page",
    unedited: 50,
  },
  {
    key: "pageOpenEdited",
    name: "100-row page opened, its texts all edited since their insert",
    read: "page",
    unedited: 0,
  },
  {
    key: "getEdited",
    name: "point read by id of a row whose text was edited since its insert",
    read: "get",
    unedited: 0,
  },
  {
    key: "pageOpenOutside",
    name: "100-row page opened, its rows inserted by a plain Convex mutation",
    read: "page",
    outside: true,
  },
  {
    key: "getOutside",
    name: "point read by id of a row inserted by a plain Convex mutation",
    read: "get",
    outside: true,
  },
  {
    key: "pageOpenBare",
    name: "100-row page of rows without a collaborative field opened",
    read: "page",
    bare: true,
  },
  {
    key: "pageRerunBare",
    name: "100-row page of rows without a collaborative field rerun after a one-row change",
    read: "rerun",
    bare: true,
  },
  {
    key: "getBare",
    name: "point read by id of a row without a collaborative field",
    read: "get",
    bare: true,
  },
  {
    key: "pageOpenChecked",
    name: "100-row page opened, its handler checking its user",
    read: "page",
    checked: true,
  },
  {
    key: "getChecked",
    name: "point read by id, its handler checking its user",
    read: "get",
    checked: true,
  },
];
const shapes =
  values.shapes === undefined
    ? SHAPES
    : SHAPES.filter(({ key }) => values.shapes?.split(",").includes(key));
const SHAPED_PAGE = 100;
/**
 * The ms within which a writer's own watch shows a keystroke that waited on no network. The
 * bench's bound, no number of the specification: an own write reads back at once
 * (docs/spec/queries/watches.yaml, OwnWrites), a few ms here, and the rest is a loaded machine's.
 */
const OWN_MS = 20;
/** Calls of each write shape measured under the call stamps a size. */
const SHAPES_STAMPED = 5;

/** The `at`th sample's body, `bytes` long: samples part in their first characters alone. */
const shapedBody = (at: string, bytes: number): string => `${at} `.padEnd(bytes, "lorem ipsum ");

/** A client of one arm that calls a shape's write: a device's push, or Convex's own mutations. */
interface ShapeWriter {
  call(list: readonly Record<string, Value>[]): Promise<{ local?: number }>;
}

/**
 * Each shape on the writer device and as its plain twin over Convex's own client, with context
 * reuse as Embedded's modules have it (the twin the gates compare against) and without, all ending
 * at the same event: a write once the deployment answered it and the caller's client holds nothing in
 * flight (the device's push answered; Convex's mutation reflected in its queries), a page or row
 * once its first answer lands, a rerun once the changed row shows in the held page. Seeds run in
 * windows of their own, so a shape's window counts its calls alone; then each write shape's device
 * calls again under the call stamps, which count its crossings.
 */
const shapesAxis = async (size: number): Promise<void> => {
  const owner = await writing();
  // The writer's first start mints the account's keyring and pushes it; that is no shape's work.
  await owner.hold("keys", "_embedded/keys:state");
  await owner.until("keys", '"kind":"unlocked"');
  await owner.ask("drop", { tag: "keys" });
  const plain = new ConvexClient(backend.url, { logger: false });
  const plainOther = new ConvexClient(backend.url, { logger: false });
  /** The plain client of the shapes that check their user, signed in as the devices are. */
  const plainSigned = new ConvexClient(backend.url, { logger: false });
  let signed = await passkey.signIn(backend.url, USER);
  plainSigned.setAuth(async ({ forceRefreshToken }) => {
    if (forceRefreshToken)
      signed = (await Passkey.refreshed(backend.url, signed.refresh)) ?? signed;
    return signed.access;
  });
  /** The relays of the devices some way from the deployment. */
  const relays: Lag[] = [];
  try {
    let other: Device | undefined;
    const twin = { device: "shapes", plain: "twins", unreused: "colds" } as const;
    type Arm = keyof typeof twin;
    /** The function `name` of the module an arm's shape calls: its `Checked` twin where it checks its user. */
    const calledBy = (arm: Arm, { checked }: Shape, name: string): string =>
      `${twin[arm]}${checked === true ? "Checked" : ""}:${name}`;
    const writers = async (
      arm: Arm,
      count: number,
      called = `${twin[arm]}:write`,
      clients: readonly ConvexClient[] = [plain, plainOther],
    ): Promise<ShapeWriter[]> => {
      if (arm !== "device")
        return clients.slice(0, count).map((client) => ({
          call: async (list) => {
            await Promise.all(
              list.map((args) => client.mutation(makeFunctionReference<"mutation">(called), args)),
            );
            return {};
          },
        }));
      if (count > 1 && other === undefined) {
        other = device();
        await other.start();
        await linked(other);
      }
      return [owner, other].slice(0, count).map((each) => ({
        call: async (list) => {
          if (each === undefined) throw new Error("no second device");
          return await each.ask<{ local: number }>("burst", { name: called, list });
        },
      }));
    };
    const write = { reads: 0, inserts: 0, fields: 0 };
    const seeded = (group: string, inserts: number, { bare }: Pick<Shape, "bare"> = {}) => ({
      ...write,
      group,
      inserts,
      fields: bare === true ? 0 : 1,
      body: shapedBody("0", 100),
    });
    /** The rows of a read shape's `group`, inserted, then edited where the shape says. */
    const planted = async (arm: Arm, group: string, shape: Shape): Promise<unknown> => {
      const { unedited, outside } = shape;
      const seed = seeded(group, SHAPED_PAGE, shape);
      const made =
        outside === true && arm === "device"
          ? await hosted.mutation("ranges:outside", {
              group,
              inserts: seed.inserts,
              body: seed.body,
            })
          : await hosted.mutation(`${twin[arm]}:write`, seed);
      if (unedited !== undefined) await hosted.mutation(`${twin[arm]}:touch`, { group, unedited });
      return made;
    };
    const ids = (value: unknown): string[] =>
      Array.isArray(value) ? value.map((id) => text(id) ?? "") : [];
    const pageIds = (answer: unknown): string[] => {
      const rows = record(answer)?.page;
      return ids((Array.isArray(rows) ? rows : []).map((row: unknown) => record(row)?._id));
    };
    const page = (group: string) => ({
      group,
      paginationOpts: { numItems: SHAPED_PAGE, cursor: null },
    });
    /** Plain's first answer of `name(args)`, and each later one to `answered`. */
    const watched = (
      name: string,
      args: Record<string, Value>,
      answered: (answer: unknown) => void = () => undefined,
      client = plain,
    ): { first: Promise<unknown>; stop: () => void } => {
      const first = Promise.withResolvers<unknown>();
      const stop = client.onUpdate(
        makeFunctionReference<"query">(name),
        args,
        (answer: unknown) => {
          first.resolve(answer);
          answered(answer);
        },
      );
      return { first: first.promise, stop };
    };
    /** A text of `paragraphs` paragraphs, two a writer, each with a space past column 40. */
    const paragraphed = (paragraphs: number): string =>
      Array.from({ length: paragraphs }, (_, k) => shapedBody(`p${k}`, 200).trimEnd()).join("\n\n");
    /** Resolves once the deployment's newest scheduled jobs have all run. */
    const settled = (): Promise<void> =>
      new Promise((resolve) => {
        const stop = watcher.onUpdate(
          makeFunctionReference<"query">("ranges:pending"),
          {},
          (count) => {
            if (count !== 0) return;
            stop();
            resolve();
          },
        );
      });

    /**
     * One shape's calls on one arm in `window`, `samples` of them: each call's time. `pass` names
     * the pass it serves: the counted one, the device's watch of its own write, or the stamps'.
     */
    const measure = async (
      shape: Shape,
      arm: Arm,
      samples: number,
      window: string,
      pass: "counted" | "shown" | "stamped" = "counted",
    ): Promise<{ ms: number[]; local: number[]; shown: number[]; offline: number[] }> => {
      const group = window.replaceAll(" ", "-");
      const showing = pass === "shown";
      const client = shape.checked === true ? plainSigned : plain;
      const ms: number[] = [];
      const local: number[] = [];
      const shown: number[] = [];
      const offline: number[] = [];
      // The shape before it, and the device's own start, leave nothing running into this window.
      await owner.ask("idle");
      await settled();
      if (shape.typed !== undefined) {
        // Each writer types its mark into its own paragraph of the text its client shows, through
        // `type`, as an editor writes after a keystroke; a round keeps the deployment's text where
        // it is the round's text with every mark in its paragraph and nothing else changed.
        const { writers: count, gap = 0, first: fresh = false } = shape.typed;
        const paragraphs = 2 * count;
        const seed = paragraphed(paragraphs);
        // A base each writer can mark: every paragraph there, each with a space past column 40.
        const usable = (value: string): boolean => {
          const split = value.split("\n\n");
          return split.length === paragraphs && split.every((one) => one.indexOf(" ", 40) > 0);
        };
        // Starts the second writer's device where none runs yet.
        await writers(arm, count);
        const table = arm === "device" ? "shaped" : "plainShaped";
        /** A writer's client: its text once it shows `base`, and its typing. */
        interface View {
          /** `guard` ends a wait that would never end: the owner's `rounds`, its STUCK. */
          shown(base: string, guard: Promise<number>): Promise<string>;
          /** Types round `at`'s mark into the text it shows at the call, once `upon` came. */
          type(at: number, upon?: Reached): Promise<{ local?: number }>;
          stop(): Promise<void>;
        }
        const open = async (group: string): Promise<View[]> => {
          const seeded = { ...write, group, inserts: 1, fields: 1, body: seed };
          const first =
            (arm === "device"
              ? ids((await owner.mutate(`${twin[arm]}:write`, seeded)).value)[0]
              : ids(
                  await plain.mutation(
                    makeFunctionReference<"mutation">(`${twin[arm]}:write`),
                    seeded,
                  ),
                )[0]) ?? "";
          if (arm === "device") await owner.ask("idle");
          const opened = await Promise.all(
            Array.from({ length: count }, async (_, by): Promise<View> => {
              const each = by === 0 ? owner : other;
              if (arm === "device") {
                if (each === undefined) throw new Error(`${window}: no device for writer ${by}`);
                let id = first;
                if (by > 0) {
                  await each.hold("typedPage", `${twin[arm]}:page`, page(group));
                  id = pageIds(await each.ask("read", { tag: "typedPage" }))[0] ?? "";
                  await each.ask("drop", { tag: "typedPage" });
                }
                await each.hold("typed", `${twin[arm]}:get`, { id });
                return {
                  shown: async (base) => {
                    // A device's wait fails by its own STUCK. The row's own `f0`, closed by its
                    // quote: `body` holds the seed too.
                    await each.until("typed", `"f0":${JSON.stringify(base)}`);
                    return text(record(await each.ask("read", { tag: "typed" }))?.f0) ?? "";
                  },
                  type: async (at, upon) =>
                    await each.ask<{ local: number }>("type", {
                      tag: "typed",
                      name: `${twin[arm]}:type`,
                      args: { id },
                      by,
                      at,
                      ...upon,
                    }),
                  stop: async () => {
                    await each.ask("drop", { tag: "typed" });
                  },
                };
              }
              // A watch error stays, failing every later wait; a wait that never sees its text
              // fails by the owner's hang guard, as a device's stuck wait does.
              let last: string | undefined;
              let failed: Error | undefined;
              const waiting = new Set<{ base: string } & PromiseWithResolvers<string>>();
              const typist = by === 0 ? plain : plainOther;
              const unwatch = typist.onUpdate(
                makeFunctionReference<"query">(`${twin[arm]}:get`),
                { id: first },
                (answer: unknown) => {
                  last = text(record(answer)?.f0);
                  for (const wait of waiting)
                    if (last === wait.base) {
                      wait.resolve(last);
                      waiting.delete(wait);
                    }
                },
                (error: Error) => {
                  failed = error;
                  for (const wait of waiting) wait.reject(error);
                  waiting.clear();
                },
              );
              return {
                shown: async (base, guard) => {
                  if (failed !== undefined) throw failed;
                  if (last === base) return base;
                  const wait = { base, ...Promise.withResolvers<string>() };
                  waiting.add(wait);
                  const seen = await Promise.race([wait.promise, guard.then(() => undefined)]);
                  waiting.delete(wait);
                  if (seen === undefined)
                    throw new Error(
                      `${window}: writer ${by}'s watch still not showing the round's text after ` +
                        "the owner's hang guard",
                    );
                  return seen;
                },
                type: async (at) => {
                  if (last === undefined) throw new Error(`${window}: writer ${by} shows no text`);
                  await typist.mutation(makeFunctionReference<"mutation">(`${twin[arm]}:type`), {
                    id: first,
                    f0: marked(last, by, at),
                  });
                  return {};
                },
                stop: async () => unwatch(),
              };
            }),
          );
          // Each editor's first answer, the seed, before the counted window opens.
          const guard = owner.ask<number>("rounds", { parallel: true });
          for (const [by, value] of (
            await Promise.all(opened.map((view) => view.shown(seed, guard)))
          ).entries())
            if (value !== seed) throw new Error(`${window}: writer ${by} shows another text`);
          return opened;
        };
        let views = await timed(`${window} seed`, () => open(group));
        let base = seed;
        // What reaches a device whose user has not typed in the text yet is `first`'s to judge.
        if (!fresh)
          for (const [by, view] of views.entries()) {
            await view.shown(base, owner.ask<number>("rounds", { parallel: true }));
            await view.type(-1);
            await settled();
            base = marked(base, by, -1);
          }
        let passed = 0;
        let miss: string | undefined;
        await timed(window, async () => {
          for (let at = 0; at < samples; at++) {
            const typedIn = fresh ? `${group}-${at}` : group;
            if (fresh) {
              for (const view of views) await view.stop();
              views = await open(typedIn);
              base = seed;
            }
            const guard = owner.ask<number>("rounds", { parallel: true });
            const shown = await Promise.all(views.map((view) => view.shown(base, guard)));
            for (const [by, value] of shown.entries())
              if (value !== base) throw new Error(`${window}: writer ${by} shows another text`);
            const began = performance.now();
            const answered = await Promise.all(
              views.map(async (view, by) => {
                if (by > 0 && gap > 0)
                  await new Promise((resolve) => setTimeout(resolve, by * gap));
                return await view.type(
                  at,
                  fresh && by > 0 ? { mark: `[w0r${at + 1}]`, turns: at } : undefined,
                );
              }),
            );
            // From the last writer's call, so a gapped round reads beside one typed at once.
            ms.push(performance.now() - began - (count - 1) * gap);
            const called = answered[0]?.local;
            if (called !== undefined) local.push(called);
            await settled();
            const expected = views.reduce((value, _, by) => marked(value, by, at), base);
            const held = text(await hosted.query("ranges:typed", { table, group: typedIn }));
            if (held === expected) passed += 1;
            else miss ??= held ?? "null";
            if (held === undefined || !usable(held))
              throw new Error(`${window}: round ${at + 1} left a text no writer can mark`);
            base = held;
          }
        });
        for (const view of views) await view.stop();
        report({
          axis: "shapes",
          size,
          operation: `${arm}: ${shape.name}, rounds keeping every mark whole and the rest unchanged`,
          counted: { rounds: samples, kept: passed },
          ...(arm !== "device" || passed === samples
            ? {}
            : { red: `${samples - passed} of ${samples} rounds lost a writer's mark` }),
        });
        if (miss !== undefined) console.log(`typed ${arm} first miss: ${JSON.stringify(miss)}`);
      }
      if (shape.write !== undefined) {
        const { reads = 0, inserts = 0, fields = 0, bytes = 100, edit, records = 1 } = shape.write;
        const calling = await writers(
          arm,
          shape.write.writers ?? 1,
          calledBy(arm, shape, "write"),
          shape.checked === true ? [plainSigned] : undefined,
        );
        // Each writer's id of the seeded row it edits: the second device's from the page it holds.
        const targets = await timed(`${window} seed`, async () => {
          const [first = ""] =
            arm === "device"
              ? ids((await owner.mutate(`${twin[arm]}:write`, seeded(group, 10))).value)
              : ids(
                  await plain.mutation(
                    makeFunctionReference<"mutation">(`${twin[arm]}:write`),
                    seeded(group, 10),
                  ),
                );
          if (arm === "device") await owner.ask("idle");
          if (calling.length === 1 || arm !== "device" || other === undefined)
            return [first, first];
          await other.hold("shapedOther", `${twin[arm]}:page`, page(group));
          return [first, pageIds(await other.ask("read", { tag: "shapedOther" }))[0] ?? ""];
        });
        // Where `showing`, the device watches the row its write changes, as its screen would.
        if (showing)
          await owner.hold(
            "shapedShown",
            edit === undefined ? `${twin[arm]}:latest` : `${twin[arm]}:get`,
            edit === undefined ? { group } : { id: targets[0] ?? "" },
          );
        await timed(window, async () => {
          for (let at = 0; at < samples; at++) {
            if (shape.write?.idle === true) await settled();
            const seen = showing
              ? owner.until("shapedShown", `"${edit ?? "body"}":"${at + 1} `)
              : undefined;
            const began = performance.now();
            const writes = Promise.all(
              calling.map((writer, by) => {
                const args = {
                  group,
                  reads,
                  inserts,
                  fields,
                  body: shapedBody(`${at + 1}${by === 0 ? "" : "b"}`, bytes),
                  ...(edit === undefined ? {} : { edit: { id: targets[by] ?? "", field: edit } }),
                };
                return writer.call(Array.from({ length: records }, () => args));
              }),
            ).then((answered) => {
              ms.push(performance.now() - began);
              return answered;
            });
            // Awaited together, so a stuck watch rejects into this step rather than unhandled.
            const [answered, watched] = await Promise.all([writes, seen]);
            const called = answered[0]?.local;
            if (called !== undefined) local.push(called);
            if (watched !== undefined) shown.push(watched.ms);
          }
        });
        // Where several writers rewrite one field, each round's text as the deployment keeps it,
        // apart from the counted window. `write` takes the field as an undeclared argument
        // (`body: v.string()`), so the later write stands whole, a held field's as a plain
        // column's last committed write (docs/spec/fields/merge.yaml, Turn): any other text is
        // one no writer wrote.
        if (calling.length > 1 && edit !== undefined && pass === "counted") {
          const kept = await timed(`${window} kept`, async () => {
            const texts: string[] = [];
            for (let at = 0; at < samples; at++) {
              await Promise.all(
                calling.map((writer, by) =>
                  writer.call([
                    {
                      group,
                      reads,
                      inserts,
                      fields,
                      body: shapedBody(`k${at + 1}w${by}`, bytes),
                      edit: { id: targets[by] ?? "", field: edit },
                    },
                  ]),
                ),
              );
              await settled();
              // The device names its row by lineage: the deployment's copy is the one row
              // rewritten.
              const listed = record(await hosted.query(`${twin[arm]}:page`, page(group)))?.page;
              const values = (Array.isArray(listed) ? listed : []).map(
                (row: unknown) => text(record(row)?.[edit]) ?? "",
              );
              const edited = values.filter((value) => value.startsWith("k"));
              if (edited.length !== 1)
                throw new Error(`${window}: ${edited.length} rows edited, not the writers' one`);
              texts.push(edited[0] ?? "");
            }
            return texts;
          });
          // A round is whole where the field holds one writer's rewrite exactly; a round holding
          // text no writer wrote is red.
          const unwritten = kept.flatMap((value, at) =>
            calling.some((_, by) => value === shapedBody(`k${at + 1}w${by}`, bytes))
              ? []
              : [`round ${at + 1} holds ${value.split(" ")[0]}`],
          );
          report({
            axis: "shapes",
            size,
            operation: `${arm}: ${shape.name}, rounds whose text is one writer's whole`,
            counted: {
              rounds: kept.length,
              whole: kept.length - unwritten.length,
              unwritten: unwritten.length,
            },
            ...(unwritten.length === 0 ? {} : { red: unwritten.join("; ") }),
          });
          console.log(`kept ${arm}: ${JSON.stringify(kept.map((value) => value.split(" ")[0]))}`);
        }
        if (showing) await owner.ask("drop", { tag: "shapedShown" });
        if (calling.length > 1 && arm === "device")
          await other?.ask("drop", { tag: "shapedOther" });
      }
      if (shape.read === "page") {
        await timed(`${window} seed`, async () => {
          for (let at = 0; at < samples; at++) await planted(arm, `${group}-${at}`, shape);
        });
        await timed(window, async () => {
          for (let at = 0; at < samples; at++) {
            const args = page(`${group}-${at}`);
            const name = calledBy(arm, shape, "page");
            if (arm === "device") {
              ms.push((await owner.hold(`shaped#${at}`, name, args)).ms);
              await owner.ask("drop", { tag: `shaped#${at}` });
              continue;
            }
            const began = performance.now();
            const opened = watched(name, args, undefined, client);
            await opened.first;
            ms.push(performance.now() - began);
            opened.stop();
          }
        });
        if (arm === "device") {
          // The same pages, dropped, opened again offline: each answered from the store, which keeps
          // what a dropped page listed (docs/spec/queries/watches.yaml, Upgraded), and checked to list
          // every row its seed wrote.
          await owner.ask("unplug");
          const short: number[] = [];
          await timed(`${window} offline`, async () => {
            for (let at = 0; at < samples; at++) {
              const opened = await owner.hold(
                `offline#${at}`,
                calledBy(arm, shape, "page"),
                page(`${group}-${at}`),
              );
              offline.push(opened.ms);
              if (opened.rows !== SHAPED_PAGE) short.push(opened.rows);
              await owner.ask("drop", { tag: `offline#${at}` });
            }
          });
          await owner.ask("replug");
          if (short.length > 0)
            throw new Error(`offline pages listed ${short.join(", ")} rows, not ${SHAPED_PAGE}`);
        }
      }
      if (shape.read === "rerun" || shape.read === "get") {
        const getting = calledBy(arm, shape, "get");
        let last = "";
        const waiting: (() => void)[] = [];
        const { rows, held, stop } = await timed(`${window} seed`, async () => {
          const rows = ids(await planted(arm, group, shape));
          if (arm === "device") {
            await owner.hold("shaped", `${twin[arm]}:page`, page(group));
            return {
              rows,
              held: pageIds(await owner.ask("read", { tag: "shaped" })),
              stop: () => void owner.ask("drop", { tag: "shaped" }),
            };
          }
          const opened = watched(`${twin[arm]}:page`, page(group), (answer) => {
            last = JSON.stringify(answer);
            for (const wake of waiting.splice(0)) wake();
          });
          return { rows, held: pageIds(await opened.first), stop: opened.stop };
        });
        const shown = async (needle: string): Promise<void> => {
          if (arm === "device") await owner.until("shaped", needle);
          else while (!last.includes(needle)) await new Promise<void>((wake) => waiting.push(wake));
        };
        await timed(window, async () => {
          for (let at = 0; at < samples; at++) {
            const began = performance.now();
            const id = held[at % held.length] ?? "";
            if (shape.read === "rerun") {
              const needle = `Rerun ${group}-${at}`;
              // Awaited together, so a stuck watch rejects into this step rather than unhandled.
              await Promise.all([
                shown(needle),
                hosted.mutation(`${twin[arm]}:write`, {
                  ...write,
                  group,
                  body: needle,
                  edit: { id: rows[(at * 37) % rows.length] ?? "", field: "body" },
                }),
              ]);
            } else if (arm === "device") {
              // The device's own time to the first answer; dropping the watch after it is no read's.
              ms.push((await owner.hold(`got#${at}`, getting, { id })).ms);
              await owner.ask("drop", { tag: `got#${at}` });
              continue;
            } else await client.query(makeFunctionReference<"query">(getting), { id });
            ms.push(performance.now() - began);
          }
        });
        if (shape.read === "get" && arm === "device") {
          await owner.ask("unplug");
          const missed: string[] = [];
          await timed(`${window} offline`, async () => {
            for (let at = 0; at < samples; at++) {
              const id = held[at % held.length] ?? "";
              offline.push((await owner.hold(`offline#${at}`, getting, { id })).ms);
              if (text(record(await owner.ask("read", { tag: `offline#${at}` }))?._id) !== id)
                missed.push(id);
              await owner.ask("drop", { tag: `offline#${at}` });
            }
          });
          await owner.ask("replug");
          if (missed.length > 0) throw new Error(`offline point reads missed ${missed.join(", ")}`);
        }
        stop();
      }
      return { ms, local, shown, offline };
    };
    /**
     * `measure`, its shape's row reported red as not measured where an online device's step never
     * ends (the device's `STUCK writer` error, which names it and what it waited for); the axis then
     * ends, since that device takes no further step.
     */
    const measured = async (...args: Parameters<typeof measure>): ReturnType<typeof measure> => {
      try {
        return await measure(...args);
      } catch (error) {
        const [shape, arm] = args;
        if (String(error).includes("STUCK writer"))
          report({
            axis: "shapes",
            size,
            operation: `${arm}: ${shape.name}`,
            red: `not measured, writer stuck: ${String(error).slice(0, 600)}`,
          });
        throw error;
      }
    };

    /**
     * A typing shape's row on a device: `samples` keystrokes, one every `every` ms whatever is
     * answered, each the text the writer's own watch shows with one mark more. Two rows, each a
     * gate of its own: red unless the deployment's text keeps every mark, and red unless the
     * writer's own watch showed each within {@link OWN_MS} of its call. A device's own write reads
     * back at once, online, before the deployment's copy lands (docs/spec/queries/watches.yaml,
     * OwnWrites), so no keystroke waits on the network and none is written from a text lacking
     * the one before it. The paragraph typed into opens with a character outside the basic plane,
     * which a device and a deployment counting a chunk's length in different units would hash
     * apart (docs/spec/fields/log.yaml, Issued). With `beside`, another writer types into another
     * paragraph meanwhile, each keystroke the text their own watch shows with one mark more, and
     * the first row is red unless the deployment keeps theirs too: two writers in one field keep
     * both (docs/spec/fields/merge.yaml, Both).
     */
    const typing = async (
      shape: Shape,
      every: number,
      lag: number | undefined,
      beside?: number,
    ): Promise<void> => {
      const window = `shapes ${size} ${shape.name}`;
      const group = window.replaceAll(" ", "-");
      await owner.ask("idle");
      await settled();
      let each = owner;
      if (lag !== undefined) {
        const relay = await Lag.open(backend.url, lag);
        relays.push(relay);
        each = device(relay.url);
        await each.start();
        await linked(each);
      }
      const seed = paragraphed(beside === undefined ? 2 : 4).replace("\n\n", "\n\n\u{1F600} ");
      const [id = ""] = ids(
        (await each.mutate("shapes:write", { ...write, group, inserts: 1, fields: 1, body: seed }))
          .value,
      );
      await each.ask("idle");
      await settled();
      await each.hold("typed", "shapes:get", { id });
      await each.until("typed", `"f0":${JSON.stringify(seed)}`);
      await each.ask("record", { tag: "typed" });
      if (beside !== undefined) {
        await owner.hold("beside", "shapes:get", { id });
        await owner.until("beside", `"f0":${JSON.stringify(seed)}`);
      }
      /** The other writer's calls, one every `beside` ms into another paragraph. */
      const others: Promise<{ at: number; refused?: string }>[] = [];
      /** Each keystroke's call: the device's own wall time at it, and its error where it failed. */
      const calls: Promise<{ at: number; refused?: string }>[] = [];
      const began = performance.now();
      for (let at = 0; at < SAMPLES; at++) {
        const wait = began + at * every - performance.now();
        if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
        if (beside !== undefined && others.length * beside <= at * every) {
          others.push(
            owner.ask<{ at: number; refused?: string }>("type", {
              tag: "beside",
              name: "shapes:type",
              args: { id },
              by: 1,
              at: others.length,
              parallel: true,
              beside: true,
            }),
          );
        }
        calls.push(
          each.ask<{ at: number; refused?: string }>("type", {
            tag: "typed",
            name: "shapes:type",
            args: { id },
            by: 0,
            at,
            parallel: true,
            beside: true,
          }),
        );
      }
      const made = await Promise.all(calls);
      const theirs = await Promise.all(others);
      await each.ask("idle");
      if (beside !== undefined) {
        await owner.ask("idle");
        await owner.ask("drop", { tag: "beside" });
      }
      await settled();
      const held = text(await hosted.query("ranges:typed", { table: "shaped", group })) ?? "";
      const seen = await each.ask<{ at: number; text: string }[]>("recorded", { tag: "typed" });
      await each.ask("drop", { tag: "typed" });
      const marks = made.map((_, at) => `[w0r${at + 1}] `);
      const kept = marks.filter((mark) => held.includes(mark)).length;
      /** Each keystroke's ms until the writer's own watch showed its mark, of those it showed. */
      const own = marks.flatMap((mark, at) => {
        const first = seen.find(({ text: answer }) => answer.includes(mark))?.at;
        return first === undefined ? [] : [first - (made[at]?.at ?? first)];
      });
      const prompt = own.filter((ms) => ms <= OWN_MS).length;
      const refused = [...made, ...theirs].flatMap((call) =>
        call.refused === undefined ? [] : [call.refused],
      );
      const stood = theirs.filter((_, at) => held.includes(`[w1r${at + 1}] `)).length;
      report({
        axis: "shapes",
        size,
        operation: `device: ${shape.name}, keystrokes the deployment keeps`,
        ms: spread(own),
        counted: {
          keystrokes: SAMPLES,
          kept,
          refused: refused.length,
          ...(theirs.length === 0 ? {} : { others: theirs.length, othersKept: stood }),
        },
        ...(kept === SAMPLES && stood === theirs.length
          ? {}
          : {
              red: `of ${SAMPLES} keystrokes the deployment's text keeps ${kept}${theirs.length === 0 ? "" : `, and ${stood} of the other writer's ${theirs.length}`}${refused[0] === undefined ? "" : `; ${refused.length} calls failed, the first: ${refused[0]}`}`,
            }),
      });
      report({
        axis: "shapes",
        size,
        operation: `device: ${shape.name}, keystrokes its own watch shows within ${OWN_MS} ms`,
        ms: spread(own),
        counted: { keystrokes: SAMPLES, shown: own.length, shownWithinOwnMs: prompt },
        ...(prompt === SAMPLES
          ? {}
          : {
              red: `of ${SAMPLES} keystrokes the writer's own watch showed ${own.length}, ${prompt} of them within ${OWN_MS} ms of the call`,
            }),
      });
    };

    /**
     * A reading shape's row: a device far from the deployment holding a note while its writer,
     * beside the deployment, types a keystroke every `every` ms, so the text folds about as often as
     * one of the reader's round trips takes. It is red unless the reader's watch showed, before the
     * writer's last keystroke, every mark the deployment kept in the first half of the typing: a
     * writer who never pauses holds back no reader for good.
     */
    const reading = async (
      shape: Shape,
      { every, lag, wrote }: NonNullable<Shape["reading"]>,
    ): Promise<void> => {
      const group = `shapes ${size} ${shape.name}`.replaceAll(" ", "-");
      await owner.ask("idle");
      await settled();
      const relay = await Lag.open(backend.url, lag);
      relays.push(relay);
      const reader = device(relay.url);
      await reader.start();
      await linked(reader);
      let typed = paragraphed(4);
      const [id = ""] = ids(
        (
          await owner.mutate("shapes:write", {
            ...write,
            group,
            inserts: 1,
            fields: 1,
            body: typed,
          })
        ).value,
      );
      await owner.ask("idle");
      await settled();
      await owner.hold("written", "shapes:get", { id });
      await reader.hold("read", "shapes:get", { id });
      await reader.until("read", `"f0":${JSON.stringify(typed)}`);
      if (wrote) {
        typed = marked(typed, 1, 0);
        await reader.mutate("shapes:type", { id, f0: typed });
        await reader.ask("idle");
        await settled();
      }
      await owner.until("written", `"f0":${JSON.stringify(typed)}`);
      await reader.ask("record", { tag: "read" });
      /** The deployment's text at each of its changes, as a plain client beside it sees them. */
      const kept: { at: number; text: string }[] = [];
      const plainly = new ConvexClient(backend.url, { logger: false });
      const opened = Promise.withResolvers<void>();
      plainly.onUpdate(
        makeFunctionReference<"query">("ranges:typed"),
        { table: "shaped", group },
        (answer: unknown) => {
          kept.push({ at: performance.timeOrigin + performance.now(), text: text(answer) ?? "" });
          opened.resolve();
        },
      );
      await opened.promise;
      const calls: Promise<{ at: number; refused?: string }>[] = [];
      const began = performance.now();
      for (let at = 0; at < SAMPLES; at++) {
        const wait = began + at * every - performance.now();
        if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
        typed = marked(typed, 0, at);
        calls.push(
          owner.ask<{ at: number; refused?: string }>("burst", {
            name: "shapes:type",
            list: [{ id, f0: typed }],
            parallel: true,
            beside: true,
          }),
        );
      }
      const made = await Promise.all(calls);
      await owner.ask("idle");
      await settled();
      await reader.until("read", `[w0r${SAMPLES}] `);
      await plainly.close();
      const seen = await reader.ask<{ at: number; text: string }[]>("recorded", { tag: "read" });
      await reader.ask("drop", { tag: "read" });
      await owner.ask("drop", { tag: "written" });
      const refused = made.flatMap((call) => (call.refused === undefined ? [] : [call.refused]));
      if (refused[0] !== undefined) throw new Error(`the writer's keystroke failed: ${refused[0]}`);
      const first = made[0]?.at ?? 0;
      const last = made.at(-1)?.at ?? 0;
      const shownAt = (answers: readonly { at: number; text: string }[], mark: string) =>
        answers.find(({ text: answer }) => answer.includes(mark))?.at;
      /** Each keystroke: when the deployment kept it, and when the reader's watch showed it. */
      const marks = made.flatMap((_, at) => {
        const mark = `[w0r${at + 1}] `;
        const landed = shownAt(kept, mark);
        const shown = shownAt(seen, mark);
        return landed === undefined || shown === undefined ? [] : [{ landed, shown }];
      });
      const due = marks.filter(({ landed }) => landed <= (first + last) / 2);
      const amid = due.filter(({ shown }) => shown < last).length;
      report({
        axis: "shapes",
        size,
        operation: `device: ${shape.name}, keystrokes its watch shows while the writer types`,
        ms: spread(marks.map(({ landed, shown }) => shown - landed)),
        counted: {
          keystrokes: SAMPLES,
          due: due.length,
          shownWhileTyping: amid,
          foldsWhileTyping: kept.filter(({ at }) => at > first && at < last).length,
          answersWhileTyping: seen.filter(({ at }) => at > first && at < last).length,
        },
        ...(due.length > 0 && amid === due.length
          ? {}
          : {
              red: `of ${due.length} keystrokes the deployment kept in the first half of the typing, the reader's watch showed ${amid} before the writer's last`,
            }),
      });
    };

    const scanned: [window: string, scans: number][] = [];
    for (const shape of shapes) {
      if (shape.typing !== undefined) {
        await typing(shape, shape.typing.every, shape.typing.lag, shape.typing.beside);
        continue;
      }
      if (shape.reading !== undefined) {
        await reading(shape, shape.reading);
        continue;
      }
      for (const arm of ["device", "plain", "unreused"] as const) {
        const window = `shapes ${size} ${shape.name} ${arm}`;
        const before = await moduleScans();
        const { ms, local, offline } = await measured(shape, arm, SAMPLES, window);
        scanned.push([window, (await moduleScans()) - before]);
        // `local`: from the call until the device committed the write to its store and outbox.
        const committed = spread(local);
        report(
          {
            axis: "shapes",
            size,
            operation: `${arm === "unreused" ? "plain without context reuse" : arm}: ${shape.name}`,
            ms: spread(ms),
            ...(local.length === 0
              ? {}
              : { counted: { localP50Ms: committed.p50, localP99Ms: committed.p99 } }),
          },
          window,
          SAMPLES *
            (shape.write?.records ?? 1) *
            (shape.write?.writers ?? shape.typed?.writers ?? 1),
        );
        if (offline.length > 0)
          report({
            axis: "shapes",
            size,
            operation: `${arm}: ${shape.name}, offline from the store`,
            ms: spread(offline),
          });
      }
    }
    // A window that reads any ran on a backend not restarted since the deploy, so its times hold the
    // reads a warm deployment does not make.
    const cold = scanned.filter(([, scans]) => scans > 0);
    report({
      axis: "shapes",
      size,
      operation: "reads of a component's modules from the database",
      counted: { windows: scanned.length, scans: cold.reduce((sum, [, scans]) => sum + scans, 0) },
      ...(cold.length === 0
        ? {}
        : { red: cold.map(([window, scans]) => `${window}: ${scans}`).join("; ") }),
    });
    const written = shapes.filter(({ write }) => write !== undefined);
    // The time until the device's own watch of the row shows its write, apart from the counted
    // windows, since that watch's reruns are no shape's calls. A shape of several writers has no
    // such event: the later rewrite of the one field stands (docs/spec/fields/merge.yaml, Turn), so
    // the earlier writer's watch never shows its own text.
    for (const shape of written.filter(({ write }) => (write?.writers ?? 1) === 1)) {
      const { shown } = await measured(
        shape,
        "device",
        SAMPLES,
        `shapes ${size} ${shape.name} shown`,
        "shown",
      );
      report({
        axis: "shapes",
        size,
        operation: `device: ${shape.name}, shown in its own watch`,
        ms: spread(shown),
      });
    }
    if (written.length > 0) {
      await stamped(true);
      try {
        for (const shape of written)
          await measured(
            shape,
            "device",
            SHAPES_STAMPED,
            `shapes ${size} ${shape.name} stamped`,
            "stamped",
          );
      } finally {
        await stamped(false);
      }
    }
  } finally {
    await plain.close();
    await plainOther.close();
    await plainSigned.close();
    for (const relay of relays) relay.close();
  }
};

const AXES: Record<string, [string, (size: number) => Promise<void>]> = {
  shapes: [SIZES.shapes, shapesAxis],
  heap: [SIZES.heap, heapAxis],
  fresh: [SIZES.fresh, freshAxis],
  pages: [SIZES.pages, pagesAxis],
  blocks: [SIZES.blocks, blocksAxis],
  history: [SIZES.history, historyAxis],
  spaces: [SIZES.spaces, spacesAxis],
  devices: [SIZES.devices, devicesAxis],
  web: [SIZES.web, webAxis],
  absorb: [SIZES.absorb, absorbAxis],
  pushed: [SIZES.pushed, pushedAxis],
};

try {
  for (const [axis, [list, run]] of Object.entries(AXES)) {
    if (!axes.has(axis)) continue;
    for (const size of sizes(list)) {
      try {
        await run(size);
      } catch (error) {
        console.log(`${axis} ${size} failed: ${String(error).slice(0, 2000)}`);
        rows.push({
          axis,
          size,
          operation: "failed",
          red: String(error).slice(0, 500),
        });
      }
    }
  }
} finally {
  if (values.hold) {
    writeFileSync(
      join(OUT, "held.json"),
      JSON.stringify({ url: backend.url, key: backend.key, scratch, passkeyFile, tokens }),
    );
    console.log(`held: ${join(OUT, "held.json")}`);
    await new Promise(() => undefined);
  }
  await Promise.all(started.map((one) => one.end().catch(() => undefined)));
  await browsing?.web.close();
  await browsing?.hosted.close();
  await plainWeb?.close();
  await watcher.close();
  await new Promise((resolve) => setTimeout(resolve, Functions.SETTLE_MS));
  await logs.close();
  const functions = new Functions(logPath, windows, new Map(), new Map());
  const completions = readFileSync(logPath, "utf8")
    .split("\n")
    .flatMap((line) => {
      try {
        const event = record(JSON.parse(line));
        return event?.kind === "Completion" ? [event] : [];
      } catch {
        return [];
      }
    });
  stampedRows(completions);
  grownRows(completions);
  pushedCountRows(completions);
  absorbedRows(completions);
  if (axes.has("pushed")) pushedRows(completions);
  openedRows(completions);
  for (const [row, { window, units, plain }] of counting) {
    const found = windows.find((one) => one.name === window);
    if (found === undefined || units === 0) {
      row.unsampled =
        found === undefined ? `its window ${window} was never timed` : "its window counted no unit";
      continue;
    }
    let runs = 0;
    let read = 0;
    let written = 0;
    let readBytes = 0;
    let pulls = 0;
    let exec = 0;
    let writtenBytes = 0;
    // Each attempt in one class: a settle's, one that lost a conflict, or one that completed.
    const attempts = { completed: 0, lost: 0, settle: 0, lostRuns: 0 };
    for (const event of row.axis === "shapes" ? functions.within(found) : []) {
      if (unshaped(event)) continue;
      const name = text(event.identifier) ?? "";
      const ms = Number(event.executionTime) * 1000;
      if (name.includes("_settle")) attempts.settle += ms;
      else if (event.occInfo) {
        attempts.lost += ms;
        attempts.lostRuns += 1;
      } else attempts.completed += ms;
    }
    const shaped = new Map<string, Record<string, unknown>[]>();
    for (const event of row.axis === "shapes" ? functions.within(found) : []) {
      if (unshaped(event)) continue;
      const name = `${text(event.componentPath) ? `${text(event.componentPath)}/` : ""}${text(event.identifier) ?? ""}`;
      const bucket = shaped.get(name);
      if (bucket === undefined) shaped.set(name, [event]);
      else bucket.push(event);
    }
    const measured =
      row.axis === "shapes"
        ? [...shaped].map(([name, events]) => [name, Functions.stats(events)] as const)
        : functions.functions(found);
    for (const [name, stats] of measured) {
      if (pulled(name)) pulls += stats.count;
      runs += stats.count;
      read += stats.databaseReadDocuments * stats.count;
      written += stats.databaseWriteDocuments * stats.count;
      readBytes += stats.databaseReadBytes * stats.count;
      writtenBytes += stats.databaseWriteBytes * stats.count;
      exec += stats.totalMs;
    }
    const per = (value: number): number => Math.round((value / units) * 10) / 10;
    const classified = attempts.completed + attempts.lost + attempts.settle;
    // `totalMs` sums each function's attempts rounded to 0.1 ms, so the two part by its rounding.
    if (row.axis === "shapes" && Math.abs(classified - exec) > 0.05 * runs + 0.1)
      row.red = `its attempts' ${Math.round(classified)} ms classified are not the ${Math.round(exec)} ms it ran`;
    row.counted = {
      ...row.counted,
      runsPerOp: per(runs),
      pullsPerOp: per(pulls),
      ...(row.axis === "web" && found.name.endsWith(" create")
        ? { listRerunsMostPerOp: listRerunsMost(functions.within(found)) }
        : {}),
      docsReadPerOp: per(read),
      docsWrittenPerOp: per(written),
      bytesReadPerOp: per(readBytes),
      ...(row.axis === "shapes"
        ? {
            bytesWritten: per(writtenBytes),
            execMs: per(attempts.completed),
            conflictedRuns: per(attempts.lostRuns),
            conflictedMs: per(attempts.lost),
            settleMs: per(attempts.settle),
          }
        : {}),
    };
    // `Functions.stats` rounds each function's mean, so the bound sums the window's raw usage.
    const raw = functions
      .within(found)
      .reduce(
        (sum, event) => sum + Number(record(event.usageStats)?.databaseReadDocuments ?? 0),
        0,
      );
    if (plain !== undefined && raw > 2 * plain * units)
      row.red = `${raw} documents read over ${units} units, past twice plain Convex's ${plain} a unit`;
  }
  writeFileSync(join(OUT, "report.json"), JSON.stringify({ rows, windows }, null, 2));
  writeFileSync(join(OUT, "functions.json"), JSON.stringify(functions.report(), null, 2));
  const lines = [
    "| axis | size | operation | n | p50 ms | p99 ms | max ms | counted | red |",
    "| --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ...rows.map(
      (row) =>
        `| ${row.axis} | ${row.size} | ${row.operation} | ${row.ms?.n ?? ""} | ${row.ms?.p50 ?? ""} | ${row.ms?.p99 ?? ""} | ${row.ms?.max ?? ""} | ${
          row.counted === undefined
            ? ""
            : Object.entries(row.counted)
                .map(([k, v]) => `${k} ${v}`)
                .join(", ")
        } | ${row.red ?? ""} |`,
    ),
  ];
  writeFileSync(join(OUT, "report.md"), `${lines.join("\n")}\n`);
  console.log(lines.join("\n"));
  for (const gate of gates(rows)) console.log(`gate ${JSON.stringify(gate)}`);
  await backend.close();
  if (rows.some((row) => row.red !== undefined || row.unsampled !== undefined))
    process.exitCode = 1;
  if (!values.keep) rmSync(scratch, { recursive: true, force: true });
}
