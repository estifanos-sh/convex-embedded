import {
  actionGeneric,
  defineSchema,
  defineTable,
  makeFunctionReference,
  mutationGeneric,
  queryGeneric,
  type ActionBuilder,
  type DataModelFromSchemaDefinition,
  type DocumentByName,
  type ExpressionOrValue,
  type FilterBuilder,
  type GenericQueryCtx,
  type IndexRange,
  type IndexRangeBuilder,
  type MutationBuilder,
  type NamedIndex,
  type NamedTableInfo,
  type OrderedQuery,
  type PaginationOptions,
  type Query,
  type QueryBuilder,
  type UserIdentity,
} from "convex/server";
import { CommitTsPlaceholder, ConvexError, v, type Infer, type Value } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import { LocalRunner } from "../../src/runtime/runner";
import { nativeModule, openNativeStore } from "./native";
import { temporaryPath } from "./runtime";
import { embedded } from "./schema";
import { forged } from "./value";

/**
 * One schema and one module of plain Convex functions, run by `convex-test` as the hosted oracle
 * and by the embedded runtime, so every observable difference is a parity finding.
 */
export const schema = defineSchema({
  items: defineTable({
    kind: v.string(),
    rank: v.number(),
    tag: v.union(v.string(), v.null()).optional(),
    nested: v.object({ a: v.number(), b: v.string().optional() }).optional(),
    big: v.int64().optional(),
    stamp: v.commitTs().optional(),
  })
    .index("by_kind_rank", ["kind", "rank"])
    .index("by_tag", ["tag"])
    .index("by_stamp", ["stamp"]),
  marks: defineTable({ label: v.string() }),
  tags: defineTable({ name: v.string() }),
});

export type DataModel = DataModelFromSchemaDefinition<typeof schema>;
type Ctx = GenericQueryCtx<DataModel>;
type Item = DocumentByName<DataModel, "items">;
type ItemsInfo = NamedTableInfo<DataModel, "items">;
type Args = Record<string, unknown>;

const query: QueryBuilder<DataModel, "public"> = queryGeneric;
const mutation: MutationBuilder<DataModel, "public"> = mutationGeneric;
const action: ActionBuilder<DataModel, "public"> = actionGeneric;

const bound = v.object({ value: v.any(), inclusive: v.boolean() });

/** One read of `items`: an index range or a scan, an order, filters, and a terminal. */
export const plan = v.object({
  index: v.union(v.literal("by_kind_rank"), v.literal("by_tag")).optional(),
  kind: v.string().optional(),
  tag: v.any().optional(),
  lower: bound.optional(),
  upper: bound.optional(),
  order: v.union(v.literal("asc"), v.literal("desc")).optional(),
  filters: v.array(v.any()).optional(),
  terminal: v.union(
    v.literal("collect"),
    v.literal("first"),
    v.literal("unique"),
    v.object({ take: v.number() }),
    v.object({
      paginate: v.object({ numItems: v.number(), cursor: v.union(v.string(), v.null()) }),
    }),
  ),
});
export type Plan = Infer<typeof plan>;

type Filter = FilterBuilder<ItemsInfo>;
type Term = ExpressionOrValue<Value | undefined>;
type Numeric = number | bigint;

const FIELDS = [
  "kind",
  "rank",
  "tag",
  "nested.a",
  "nested.b",
  "big",
  "stamp",
  "_id",
  "_creationTime",
] as const;
// The fields Convex's typed builder admits in an ordered comparison: those that are never absent.
const REQUIRED = ["kind", "rank", "_id", "_creationTime"] as const;

function fieldOf(node: Value | undefined): string | undefined {
  if (typeof node !== "object" || node === null || Array.isArray(node)) return undefined;
  const field = Reflect.get(node, "f");
  return typeof field === "string" ? field : undefined;
}

/** Stands for an absent value in a plan, since arguments cannot carry `undefined`. */
export const MISSING = "$missing";

// The filter language as data: `{ f: "path" }` reads a field, `{ op, args }` applies a builder
// call, anything else stands for itself. Arithmetic reads only `rank`, the one numeric field
// Convex's typed builder admits without a cast.
function call(node: Value | undefined): { op: string; args: Value[] } | undefined {
  if (typeof node !== "object" || node === null || Array.isArray(node)) return undefined;
  if (node instanceof ArrayBuffer || node instanceof CommitTsPlaceholder) return undefined;
  const { op, args } = node;
  if (typeof op !== "string" || !Array.isArray(args)) return undefined;
  return { op, args };
}

function term(q: Filter, node: Value | undefined): Term {
  if (node === MISSING) return undefined;
  const applied = call(node);
  if (applied === undefined) {
    const field = fieldOf(node);
    if (field === undefined) return node;
    const known = FIELDS.find((candidate) => candidate === field);
    if (known === undefined) throw new Error(`unknown field ${field}`);
    return q.field(known);
  }
  switch (applied.op) {
    case "add":
    case "sub":
    case "mul":
    case "div":
    case "mod":
    case "neg":
      return numeric(q, node);
    default:
      return truth(q, node);
  }
}

/** A term Convex's ordered comparisons admit: a value, or a field that is never absent. */
function defined(q: Filter, node: Value | undefined): ExpressionOrValue<Value> {
  const field = fieldOf(node);
  if (field !== undefined) {
    const known = REQUIRED.find((candidate) => candidate === field);
    if (known === undefined) throw new Error(`${field} may be absent`);
    return q.field(known);
  }
  const value = term(q, node);
  if (value === undefined) throw new Error("an ordered comparison needs a value");
  return value;
}

function numeric(q: Filter, node: Value | undefined): ExpressionOrValue<Numeric> {
  if (typeof node === "number" || typeof node === "bigint") return node;
  const applied = call(node);
  if (applied === undefined) {
    if (fieldOf(node) === "rank") return q.field("rank");
    throw new Error(`not a numeric term: ${JSON.stringify(node)}`);
  }
  const [l, r] = applied.args;
  switch (applied.op) {
    case "add":
      return q.add(numeric(q, l), numeric(q, r));
    case "sub":
      return q.sub(numeric(q, l), numeric(q, r));
    case "mul":
      return q.mul(numeric(q, l), numeric(q, r));
    case "div":
      return q.div(numeric(q, l), numeric(q, r));
    case "mod":
      return q.mod(numeric(q, l), numeric(q, r));
    case "neg":
      return q.neg(numeric(q, l));
    default:
      throw new Error(`not a numeric op: ${applied.op}`);
  }
}

function truth(q: Filter, node: Value | undefined): ExpressionOrValue<boolean> {
  if (typeof node === "boolean") return node;
  const applied = call(node);
  if (applied === undefined) throw new Error(`not a boolean term: ${JSON.stringify(node)}`);
  const [l, r] = applied.args;
  switch (applied.op) {
    case "eq":
      return q.eq(term(q, l), term(q, r));
    case "neq":
      return q.neq(term(q, l), term(q, r));
    case "lt":
      return q.lt(defined(q, l), defined(q, r));
    case "lte":
      return q.lte(defined(q, l), defined(q, r));
    case "gt":
      return q.gt(defined(q, l), defined(q, r));
    case "gte":
      return q.gte(defined(q, l), defined(q, r));
    case "not":
      return q.not(truth(q, l));
    case "and":
      return q.and(...applied.args.map((arg) => truth(q, arg)));
    case "or":
      return q.or(...applied.args.map((arg) => truth(q, arg)));
    default:
      throw new Error(`not a boolean op: ${applied.op}`);
  }
}

function kindRank(
  read: Plan,
  q: IndexRangeBuilder<Item, NamedIndex<ItemsInfo, "by_kind_rank">>,
): IndexRange {
  if (read.kind === undefined) return q;
  const eq = q.eq("kind", read.kind);
  const { lower, upper } = read;
  const low =
    lower === undefined
      ? eq
      : lower.inclusive
        ? eq.gte("rank", lower.value)
        : eq.gt("rank", lower.value);
  if (upper === undefined) return low;
  return upper.inclusive ? low.lte("rank", upper.value) : low.lt("rank", upper.value);
}

export async function runPlan(ctx: Ctx, read: Plan): Promise<Value> {
  const table = ctx.db.query("items");
  const { terminal } = read;
  const indexed: Query<ItemsInfo> =
    read.index === "by_kind_rank"
      ? table.withIndex("by_kind_rank", (q) => kindRank(read, q))
      : read.index === "by_tag"
        ? table.withIndex("by_tag", (q) =>
            "tag" in read ? q.eq("tag", read.tag === MISSING ? undefined : read.tag) : q,
          )
        : table;
  let query: OrderedQuery<ItemsInfo> = read.order ? indexed.order(read.order) : indexed;
  for (const filter of read.filters ?? []) query = query.filter((q) => truth(q, filter));
  if (terminal === "collect") return await query.collect();
  if (terminal === "first") return await query.first();
  if (terminal === "unique") return await query.unique();
  if ("take" in terminal) return await query.take(terminal.take);
  const options: PaginationOptions = terminal.paginate;
  const { page, isDone, continueCursor, splitCursor, pageStatus } = await query.paginate(options);
  return {
    page,
    isDone,
    continueCursor,
    splitCursor: splitCursor ?? null,
    pageStatus: pageStatus ?? null,
  };
}

const identityOf = async (ctx: { auth: { getUserIdentity(): Promise<UserIdentity | null> } }) =>
  await ctx.auth.getUserIdentity();

const ref = {
  chain: makeFunctionReference<"mutation">("parity:chain"),
  countItems: makeFunctionReference<"query">("parity:countItems"),
  fail: makeFunctionReference<"mutation">("parity:fail"),
  mark: makeFunctionReference<"mutation">("parity:mark"),
  whoamiInner: makeFunctionReference<"query">("parity:whoamiInner"),
};

function item(ctx: Ctx, id: string) {
  const known = ctx.db.normalizeId("items", id);
  if (known === null) throw new Error(`not an items id: ${id}`);
  return known;
}

export const functions = {
  seed: mutation({
    args: { docs: v.array(v.any()) },
    handler: async (ctx, args) => {
      const ids: string[] = [];
      for (const doc of args.docs) ids.push(await ctx.db.insert("items", doc));
      return ids;
    },
  }),
  insertTag: mutation({
    args: { name: v.string() },
    handler: (ctx, args) => ctx.db.insert("tags", { name: args.name }),
  }),
  insert: mutation({
    args: { doc: v.any() },
    handler: (ctx, args) => ctx.db.insert("items", args.doc),
  }),
  query: query({ args: { plan }, handler: (ctx, args) => runPlan(ctx, args.plan) }),
  queryInMutation: mutation({
    args: {
      docs: v.array(v.any()),
      plan,
      patches: v.array(v.object({ id: v.string(), partial: v.any() })).optional(),
      rollback: v.boolean().optional(),
    },
    handler: async (ctx, args) => {
      for (const doc of args.docs) await ctx.db.insert("items", doc);
      for (const patch of args.patches ?? []) {
        if (patch.partial === null) await ctx.db.delete(item(ctx, patch.id));
        else await ctx.db.patch(item(ctx, patch.id), patch.partial);
      }
      const result = await runPlan(ctx, args.plan);
      // A rolled-back step carries its reads out as error data, leaving the rows for the next.
      if (args.rollback) throw new ConvexError({ result });
      return result;
    },
  }),
  get: query({
    args: { id: v.string(), table: v.union(v.literal("items"), v.literal("tags")).optional() },
    handler: async (ctx, args) => {
      const known = ctx.db.normalizeId("items", args.id) ?? ctx.db.normalizeId("tags", args.id);
      if (known === null) return "unknown id";
      const table: "items" | "tags" | undefined = args.table;
      return table === undefined ? await ctx.db.get(known) : await ctx.db.get(table, known);
    },
  }),
  getRaw: query({
    args: { id: v.string() },
    handler: (ctx, args) => ctx.db.get(forged(args.id)),
  }),
  getRawInMutation: mutation({
    args: { id: v.string() },
    handler: (ctx, args) => ctx.db.get(forged(args.id)),
  }),
  normalize: query({
    args: { table: v.union(v.literal("items"), v.literal("tags")), id: v.string() },
    handler: (ctx, args) => ctx.db.normalizeId(args.table, args.id),
  }),
  patch: mutation({
    args: { id: v.string(), partial: v.any(), unset: v.array(v.string()).optional() },
    handler: async (ctx, args) => {
      const partial = { ...args.partial };
      for (const field of args.unset ?? []) partial[field] = undefined;
      await ctx.db.patch(item(ctx, args.id), partial);
      return await ctx.db.get(item(ctx, args.id));
    },
  }),
  replace: mutation({
    args: { id: v.string(), doc: v.any() },
    handler: async (ctx, args) => {
      await ctx.db.replace(item(ctx, args.id), args.doc);
      return await ctx.db.get(item(ctx, args.id));
    },
  }),
  remove: mutation({
    args: { id: v.string(), twice: v.boolean().optional() },
    handler: async (ctx, args) => {
      await ctx.db.delete(item(ctx, args.id));
      if (args.twice) await ctx.db.delete(item(ctx, args.id));
      return await ctx.db.get(item(ctx, args.id));
    },
  }),
  stampInsert: mutation({
    args: { kind: v.string() },
    handler: async (ctx, args) => {
      const stamp = ctx.db.vars.commitTs;
      const id = await ctx.db.insert("items", { kind: args.kind, rank: 0, stamp });
      const byIndex = await ctx.db
        .query("items")
        .withIndex("by_stamp", (q) => q.eq("stamp", stamp))
        .collect();
      const byFilter = await ctx.db
        .query("items")
        .filter((q) => q.eq(q.field("stamp"), stamp))
        .collect();
      const got = await ctx.db.get(id);
      return {
        byFilter: byFilter.map((doc) => doc._id),
        byIndex: byIndex.map((doc) => doc._id),
        pendingInGet: got?.stamp === stamp,
        doc: got,
      };
    },
  }),
  whoami: query({
    args: {},
    handler: async (ctx) => ({
      identity: await identityOf(ctx),
      nested: await ctx.runQuery(ref.whoamiInner, {}),
    }),
  }),
  whoamiInner: query({ args: {}, handler: identityOf }),
  whoamiMutation: mutation({
    args: {},
    handler: async (ctx) => ({
      identity: await identityOf(ctx),
      nested: await ctx.runQuery(ref.whoamiInner, {}),
    }),
  }),
  fail: mutation({
    args: {
      data: v.any().optional(),
      message: v.string().optional(),
      before: v.any().optional(),
    },
    handler: async (ctx, args) => {
      if (args.before !== undefined) await ctx.db.insert("items", args.before);
      if (args.message !== undefined) throw new Error(args.message);
      throw new ConvexError(args.data);
    },
  }),
  countItems: query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("items").collect()).length,
  }),
  act: action({
    args: {
      data: v.any().optional(),
      message: v.string().optional(),
      before: v.any().optional(),
    },
    handler: async (ctx, args) => {
      try {
        await ctx.runMutation(ref.fail, args);
        return { outcome: "returned" };
      } catch (error) {
        return {
          outcome: error instanceof ConvexError ? { data: error.data } : { message: String(error) },
          count: await ctx.runQuery(ref.countItems, {}),
        };
      }
    },
  }),
  mark: mutation({
    args: { label: v.string() },
    handler: (ctx, args) => ctx.db.insert("marks", { label: args.label }),
  }),
  marks: query({
    args: {},
    handler: async (ctx) => (await ctx.db.query("marks").collect()).map((m) => m.label),
  }),
  schedule: mutation({
    args: {
      jobs: v.array(
        v.object({
          at: v.number().optional(),
          atFromNow: v.number().optional(),
          after: v.number().optional(),
          label: v.string(),
        }),
      ),
      cancel: v.array(v.number()).optional(),
      cancelJobs: v.array(v.id("_scheduled_functions")).optional(),
      fail: v.boolean().optional(),
    },
    handler: async (ctx, args) => {
      const ids = [];
      for (const job of args.jobs) {
        const at = job.atFromNow === undefined ? job.at : Date.now() + job.atFromNow;
        ids.push(
          at !== undefined
            ? await ctx.scheduler.runAt(at, ref.mark, { label: job.label })
            : await ctx.scheduler.runAfter(job.after ?? 0, ref.mark, { label: job.label }),
        );
      }
      for (const index of args.cancel ?? []) {
        const id = ids[index];
        if (id !== undefined) await ctx.scheduler.cancel(id);
      }
      for (const id of args.cancelJobs ?? []) await ctx.scheduler.cancel(id);
      if (args.fail) throw new Error("after scheduling");
      return ids;
    },
  }),
  chain: mutation({
    args: { depth: v.number() },
    handler: async (ctx, args) => {
      await ctx.db.insert("marks", { label: `chain-${args.depth}` });
      if (args.depth > 0) await ctx.scheduler.runAfter(0, ref.chain, { depth: args.depth - 1 });
    },
  }),
  files: mutation({
    args: { id: v.id("_storage") },
    handler: async (ctx, args) => ({
      url: typeof (await ctx.storage.generateUploadUrl()),
      missingUrl: await ctx.storage.getUrl(args.id),
      missingMetadata: await ctx.db.system.get("_storage", args.id),
    }),
  }),
  fileDelete: mutation({
    args: { id: v.id("_storage"), fail: v.boolean().optional() },
    handler: async (ctx, args) => {
      await ctx.storage.delete(args.id);
      if (args.fail) throw new Error("after delete");
      return null;
    },
  }),
  fileStore: action({
    args: { text: v.string() },
    handler: async (ctx, args) => {
      const id = await ctx.storage.store(new Blob([args.text], { type: "text/plain" }));
      return { id, url: typeof (await ctx.storage.getUrl(id)) };
    },
  }),
  fileRead: query({
    args: { id: v.id("_storage") },
    handler: async (ctx, args) => ({
      system: await ctx.db.system.get("_storage", args.id),
      url: typeof (await ctx.storage.getUrl(args.id)),
    }),
  }),
  fileMetadata: query({
    args: { id: v.id("_storage") },
    handler: (ctx, args) => ctx.storage.getMetadata(args.id),
  }),
};

export type Outcome = { ok: unknown } | { error: string; name: string } | { convex: unknown };

interface Side {
  query(name: string, args: Args, auth?: UserIdentity): Promise<Outcome>;
  mutation(name: string, args: Args, auth?: UserIdentity): Promise<Outcome>;
  action(name: string, args: Args, auth?: UserIdentity): Promise<Outcome>;
  ids: RegExp;
}

async function outcome(run: () => Promise<unknown>): Promise<Outcome> {
  try {
    return { ok: await run() };
  } catch (error) {
    if (error instanceof ConvexError) return { convex: error.data };
    return {
      error: error instanceof Error ? error.message : String(error),
      name: error instanceof Error ? error.name : "unknown",
    };
  }
}

/** The functions as the embedded runtime loads them, stamped with their placement. */
export const embeddedModule: Record<string, unknown> = Object.fromEntries(
  Object.entries(functions).map(([name, fn]) => [
    name,
    Object.assign(fn, { __embeddedPlacement: "replicated" }),
  ]),
);

const modules = {
  "./_generated/api.js": async () => ({}),
  "./parity.js": async () => embeddedModule,
};

export const embeddedSchema = embedded(schema);

export interface SplitArgs {
  [key: string]: unknown;
  hosted: Args;
  embedded: Args;
}

/** The hosted oracle and the embedded runtime over the same functions, stepped in lockstep. */
export class Parity {
  readonly convex: TestConvex<typeof schema>;
  readonly runner: LocalRunner;
  private readonly sides: { hosted: Side; embedded: Side };

  private constructor(convex: TestConvex<typeof schema>, runner: LocalRunner) {
    this.convex = convex;
    this.runner = runner;
    const hosted: Side = {
      ids: /^[0-9]+[a-z_]+$/,
      query: (name, args, auth) =>
        outcome(() => this.hosted(auth).query(makeFunctionReference<"query">(name), args)),
      mutation: (name, args, auth) =>
        outcome(() => this.hosted(auth).mutation(makeFunctionReference<"mutation">(name), args)),
      action: (name, args, auth) =>
        outcome(() => this.hosted(auth).action(makeFunctionReference<"action">(name), args)),
    };
    const embedded: Side = {
      ids: /^[a-z_]+\|[0-9a-f]{32}$/,
      query: (name, args, auth) => outcome(() => runner.query(name, args, { auth })),
      mutation: (name, args, auth) => outcome(() => runner.mutation(name, args, { auth })),
      action: (name, args, auth) => outcome(() => runner.action(name, args, { auth })),
    };
    this.sides = { hosted, embedded };
  }

  static async open(name: string): Promise<Parity> {
    const store = await openNativeStore(nativeModule().Store, temporaryPath(name));
    await store.setup(embeddedSchema.analysis.storeSchema);
    return new Parity(
      convexTest(schema, modules),
      new LocalRunner({ parity: embeddedModule }, store, embeddedSchema.analysis.storeSchema),
    );
  }

  private hosted(auth: UserIdentity | undefined) {
    return auth === undefined ? this.convex : this.convex.withIdentity(auth);
  }

  /** Runs one step on one side only, for effects the two sides drive on different clocks. */
  one(
    side: "hosted" | "embedded",
    kind: "query" | "mutation" | "action",
    name: string,
    args: Args = {},
    auth?: UserIdentity,
  ): Promise<Outcome> {
    return this.sides[side][kind](`parity:${name}`, args, auth);
  }

  /** Runs one step on both sides; the two outcomes, hosted first. */
  async step(
    kind: "query" | "mutation" | "action",
    name: string,
    args: SplitArgs | Args = {},
    auth?: UserIdentity,
  ): Promise<[Outcome, Outcome]> {
    const split = SplitArgs.decode(args);
    const full = `parity:${name}`;
    return [
      await this.sides.hosted[kind](full, split?.hosted ?? args, auth),
      await this.sides.embedded[kind](full, split?.embedded ?? args, auth),
    ];
  }

  /** Both outcomes with ids and creation times replaced by their order of appearance. */
  shapes(outcomes: [Outcome, Outcome]): [unknown, unknown] {
    return [shape(outcomes[0], this.sides.hosted.ids), shape(outcomes[1], this.sides.embedded.ids)];
  }

  close(): void {
    this.runner.close();
  }
}

const SplitArgs = {
  decode(value: SplitArgs | Args): SplitArgs | undefined {
    const { hosted, embedded } = value;
    return typeof hosted === "object" &&
      hosted !== null &&
      typeof embedded === "object" &&
      embedded !== null &&
      Object.keys(value).length === 2
      ? { hosted: { ...hosted }, embedded: { ...embedded } }
      : undefined;
  },
};

/** The ids each side answered a step with, positionally, so a later step can address the same row. */
export function ids(outcomes: [Outcome, Outcome]): { hosted: string[]; embedded: string[] } {
  const list = (o: Outcome): string[] => {
    if (!("ok" in o)) throw new Error(`step failed: ${JSON.stringify(o)}`);
    if (typeof o.ok === "string") return [o.ok];
    if (!Array.isArray(o.ok)) throw new Error("step did not answer ids");
    return o.ok.map(String);
  };
  return { hosted: list(outcomes[0]), embedded: list(outcomes[1]) };
}

/** The same arguments for both sides with `key` set to each side's id at `index`. */
export function at(
  known: { hosted: string[]; embedded: string[] },
  index: number,
  key: string,
  rest: Args = {},
): SplitArgs {
  return {
    hosted: { ...rest, [key]: known.hosted[index] },
    embedded: { ...rest, [key]: known.embedded[index] },
  };
}

/**
 * The outcome with every id replaced by `#n` in first-seen order and every `_creationTime` by its
 * rank among the times the outcome carries, so two runtimes minting different ids compare equal
 * exactly when they answer the same rows in the same order.
 */
export function shape(outcome: Outcome, idShape: RegExp): unknown {
  const seen = new Map<string, string>();
  const times = new Set<number>();
  const collect = (value: unknown): void => {
    if (Array.isArray(value)) value.forEach(collect);
    else if (typeof value === "object" && value !== null && !(value instanceof ArrayBuffer)) {
      for (const [key, entry] of Object.entries(value)) {
        if (key === "_creationTime" && typeof entry === "number") times.add(entry);
        else collect(entry);
      }
    }
  };
  collect(outcome);
  const ranked = [...times].sort((a, b) => a - b);
  const walk = (value: unknown, key?: string): unknown => {
    if (typeof value === "string" && idShape.test(value)) {
      let token = seen.get(value);
      if (token === undefined) seen.set(value, (token = `#${seen.size}`));
      return token;
    }
    if (key === "_creationTime" && typeof value === "number") return `@${ranked.indexOf(value)}`;
    if (typeof value === "bigint") return `${value}n`;
    if (Array.isArray(value)) return value.map((entry) => walk(entry));
    if (typeof value === "object" && value !== null && !(value instanceof ArrayBuffer)) {
      return Object.fromEntries(
        Object.entries(value)
          .filter(([, entry]) => entry !== undefined)
          .map(([k, entry]) => [k, walk(entry, k)]),
      );
    }
    return value;
  };
  return walk(outcome);
}
