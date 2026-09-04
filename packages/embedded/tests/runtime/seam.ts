/**
 * The id-seam cluster of `AGENTS.md`, written from the specification rather than from the code.
 *
 * @remarks
 * Every assertion here is derived from the law text alone. Where a test fails, the failure is the
 * deliverable: it is the comparison between the specification and the implementation that the law
 * registry says nothing has been performing.
 *
 * @internal
 */
import { type DataModelFromSchemaDefinition, defineSchema, defineTable } from "convex/server";
import { compareValues, convexToJson, v } from "convex/values";
import type { GenericValidator, Validator, Value } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type {
  CountSpec,
  DocPage,
  IdMapping,
  KeyPage,
  ReadSpec,
  RemoteScope,
  RemoteSurface,
  RemoteTick,
  ResultEntry,
  RuntimeStorage,
  RuntimeStorageReader,
  StoredDoc,
  WriteBatch,
} from "../../src/storage/types";
import type { DiagnosticEvent as EmbeddedEvent } from "../../src/runtime/events";
import { decodeSkeleton, reconstruct } from "../../src/runtime/cache";
import { defineFunctions } from "../../src/runtime/functions";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { createRunner, type Runner } from "../../src/runtime/runner";
import { normalizeMutationResult } from "../../src/contract/result";
import { toRuntimeStoreSchema } from "../../src/schema/define";
import { pointerPart, validatorIdKinds, validatorIdReferences } from "../../src/schema/id";
import { getTimerTime } from "../../src/lib/time";
import { hostedId, isHostedIdShape, localIdForIndex, localIdForKey } from "../testkit/id";

const appSchema = defineSchema({
  messages: defineTable({
    channel: v.string(),
    title: v.string(),
  }).index("by_channel", ["channel"]),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const storeSchema = toRuntimeStoreSchema(appSchema);
const { mutation, query } = defineFunctions<DataModel>().replicated;

const probe: { ids?: unknown; row?: unknown; ran: number } = { ran: 0 };

function resetProbe(): void {
  probe.ids = undefined;
  probe.row = undefined;
  probe.ran = 0;
}

const functions = {
  // A projected list beside a whole-table `count()`: the count is never covered by one watch's
  // member set, so the evaluation is foreign and the read path serves the retained entry. The
  // projection means the server matches no row whole, so each row's `_id` reaches the application
  // only through the read seam's projection branch.
  feed: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) => {
      const rows = await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", channel))
        .collect();
      return {
        rows: rows.map((row) => ({ _id: row._id, title: row.title })),
        total: await ctx.db.query("messages").count(),
      };
    },
  }),
  point: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => ctx.db.get("messages", id),
  }),
  // The `returns` validator declares an id position whose value comes from the argument, never from
  // a row the query read.
  echo: query({
    args: { id: v.id("messages") },
    returns: v.object({ echoed: v.id("messages") }),
    handler: (_ctx, { id }) => Promise.resolve({ echoed: id }),
  }),
  touch: mutation({
    args: { id: v.id("messages") },
    handler: (_ctx, { id }) => {
      probe.ran += 1;
      probe.ids = [id];
      return Promise.resolve(id);
    },
  }),
  touchRecord: mutation({
    args: { ids: v.record(v.string(), v.id("messages")) },
    handler: (_ctx, { ids }) => {
      probe.ran += 1;
      probe.ids = Object.values(ids);
      return Promise.resolve(null);
    },
  }),
  touchNested: mutation({
    args: { groups: v.array(v.object({ refs: v.record(v.string(), v.id("messages")) })) },
    handler: (_ctx, { groups }) => {
      probe.ran += 1;
      probe.ids = groups.flatMap((group) => Object.values(group.refs));
      return Promise.resolve(null);
    },
  }),
  writeBack: mutation({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => {
      probe.ran += 1;
      probe.row = await ctx.db.get("messages", id);
      return null;
    },
  }),
};

/**
 * A seedable remote-capable store: docs, retained bases, id mappings and retained results go in
 * directly, and the published remote scope is captured so a test can read the key the runtime
 * formed for a watch.
 */
class SeamStore implements RuntimeStorage {
  private time = 1;
  readonly docs = new Map<string, StoredDoc>();
  readonly bases = new Map<string, StoredDoc>();
  readonly ids = new Map<string, IdMapping>();
  readonly results = new Map<string, ResultEntry>();
  scope: RemoteScope | undefined;

  seedDoc(doc: StoredDoc): void {
    this.docs.set(doc._id, doc);
  }

  seedMapping(localId: string, convexId: string): void {
    this.ids.set(`messages\0${localId}`, {
      table: "messages",
      localId,
      mapping: "mapped",
      convexId,
      createdTime: 1,
      updatedTime: 1,
    });
  }

  readonly capabilities = { hasExactBounds: false };

  readonly doc = {
    read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
      Promise.resolve(this.docs.get(id)),
    version: {
      read: (_table: string, _id: string): Promise<number | undefined> => Promise.resolve(1),
    },
    page: {
      read: (spec: ReadSpec): Promise<DocPage> =>
        Promise.resolve({ cursor: null, docs: this.rows(spec) }),
    },
    count: { read: (_spec: CountSpec): Promise<number | null> => Promise.resolve(null) },
    base: {
      read: (_table: string, id: string): Promise<StoredDoc | undefined> =>
        Promise.resolve(this.bases.get(id)),
    },
  };

  readonly crdt = {
    manifest: { read: () => Promise.resolve(undefined) },
    checkpoint: { read: () => Promise.resolve(undefined) },
    effect: {
      read: () => Promise.resolve(undefined),
      page: { read: () => Promise.resolve({ entries: [], isDone: true }) },
    },
    materialize: { read: () => Promise.resolve([]) },
    value: { read: () => Promise.resolve(undefined) },
  };

  readonly key = {
    page: {
      read: (spec: ReadSpec): Promise<KeyPage> => {
        const rows = this.rows(spec);
        return Promise.resolve({
          cursor: null,
          ids: rows.map((row) => row._id),
          creationTimes: rows.map((row) => row._creationTime),
        });
      },
    },
  };

  readonly clock = { read: (): number => this.time++ };

  readonly id = {
    write: (mapping: IdMapping): Promise<void> => {
      this.ids.set(`${mapping.table}\0${mapping.localId}`, { ...mapping });
      return Promise.resolve();
    },
    read: (table: string, localId: string): Promise<IdMapping | undefined> =>
      Promise.resolve(this.ids.get(`${table}\0${localId}`)),
    page: {
      read: (table: string): Promise<IdMapping[]> =>
        Promise.resolve([...this.ids.values()].filter((mapping) => mapping.table === table)),
    },
    delete: (table: string, localId: string): Promise<void> => {
      this.ids.delete(`${table}\0${localId}`);
      return Promise.resolve();
    },
  };

  readonly result = {
    read: (key: string): Promise<ResultEntry | undefined> => Promise.resolve(this.results.get(key)),
    write: (entry: ResultEntry): Promise<boolean> => {
      this.results.set(entry.key, entry);
      return Promise.resolve(true);
    },
    delete: (key: string): Promise<void> => {
      this.results.delete(key);
      return Promise.resolve();
    },
  };

  get remote(): RemoteSurface | undefined {
    return {
      scope: {
        write: (scope: RemoteScope): Promise<void> => {
          this.scope = scope;
          return Promise.resolve();
        },
      },
    } as unknown as RemoteSurface;
  }

  commit(_batch: WriteBatch): Promise<never> {
    return Promise.reject(new Error("SeamStore does not commit; seed directly"));
  }

  private rows(spec: ReadSpec): StoredDoc[] {
    const index = spec.index
      ? storeSchema.tables
          .find((table) => table.name === spec.table)
          ?.indexes.find((entry) => entry.name === spec.index)
      : undefined;
    const fields = [...(index?.fields ?? [])];
    for (const field of ["_creationTime", "_id"]) if (!fields.includes(field)) fields.push(field);
    const dir = spec.order === "desc" ? -1 : 1;
    const at = (doc: StoredDoc, field: string): unknown =>
      field.split(".").reduce<unknown>((cur, seg) => (cur as Record<string, unknown>)?.[seg], doc);
    return [...this.docs.values()]
      .filter((doc) => doc._id.startsWith(`${spec.table}|`))
      .sort((a, b) => {
        for (const field of fields) {
          const c = compareValues(at(a, field) as Value, at(b, field) as Value);
          if (c !== 0) return dir * c;
        }
        return 0;
      });
  }
}

function reader(
  present: Map<string, StoredDoc>,
  bases: Map<string, StoredDoc>,
  mappings: ReadonlyArray<{ localId: string; convexId: string }>,
): RuntimeStorageReader {
  return {
    doc: {
      read: (_table: string, id: string) => Promise.resolve(present.get(id)),
      version: { read: () => Promise.resolve(1) },
      page: { read: () => Promise.resolve({ cursor: null, docs: [] }) },
      count: { read: () => Promise.resolve(null) },
      base: { read: (_table: string, id: string) => Promise.resolve(bases.get(id)) },
    },
    crdt: {
      manifest: { read: () => Promise.resolve(undefined) },
      checkpoint: { read: () => Promise.resolve(undefined) },
      effect: {
        read: () => Promise.resolve(undefined),
        page: { read: () => Promise.resolve({ entries: [], isDone: true }) },
      },
      materialize: { read: () => Promise.resolve([]) },
      value: { read: () => Promise.resolve(undefined) },
    },
    key: { page: { read: () => Promise.resolve({ cursor: null, ids: [], creationTimes: [] }) } },
    id: {
      write: () => Promise.resolve(),
      read: () => Promise.resolve(undefined),
      page: {
        read: () =>
          Promise.resolve(
            mappings.map((mapping) => ({
              table: "messages",
              localId: mapping.localId,
              mapping: "mapped" as const,
              convexId: mapping.convexId,
              createdTime: 1,
              updatedTime: 1,
            })),
          ),
      },
      delete: () => Promise.resolve(),
    },
  } as unknown as RuntimeStorageReader;
}

function encode(value: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(convexToJson(value as Value)));
}

type Member = { table: string; rowId: string };

/** One row of the page membership a pull ships: the deployment owed this replica a twin for it. */
const member = (rowId: string): Member => ({ table: "messages", rowId });

function entryOf(
  skeleton: unknown,
  rows: ReadonlyArray<{ path: string; table: string; rowId: string }> = [],
  members: readonly Member[] = [],
  key = "seam",
): ResultEntry {
  return {
    key,
    function: "seam:test",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: encode(skeleton),
    paths: new TextEncoder().encode(JSON.stringify({ rows, members })),
    skeletonHash: "h",
    clock: 1,
  };
}

function tick(changedTables: string[], changedResults: string[]): RemoteTick {
  return {
    changedResults,
    changedTables,
    pullAttempted: 1,
    pullDiagnostics: 0,
    pullChangesApplied: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushRebases: 0,
    pushed: 0,
    pushFailed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: changedTables.length,
    sent: 0,
    receiptsPushed: 0,
    storeJobs: 0,
  };
}

function runner(store: SeamStore, events?: EmbeddedEvent[]): Runner {
  return createRunner({ seam: functions }, store, storeSchema, {
    remote: true,
    ...(events ? { emit: (event: EmbeddedEvent) => events.push(event) } : {}),
  });
}

async function nextUpdate<T>(updates: T[], seen: number): Promise<T> {
  const started = getTimerTime();
  while (updates.length <= seen) {
    if (getTimerTime() - started > 1_000)
      throw new Error(`timed out waiting for update ${seen + 1}`);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
  return updates[seen] as T;
}

async function publishedKey(store: SeamStore): Promise<string> {
  await vi.waitFor(
    () => {
      if (store.scope === undefined) throw new Error("scope not published");
    },
    { timeout: 1_000 },
  );
  return store.scope!.subscriptions[0]!.resultCacheKey;
}

/** Every string anywhere in `value`, so a published result can be searched for wire currency. */
function strings(value: unknown, found: string[] = []): string[] {
  if (typeof value === "string") found.push(value);
  else if (Array.isArray(value)) for (const item of value) strings(item, found);
  else if (value !== null && typeof value === "object")
    for (const item of Object.values(value)) strings(item, found);
  return found;
}

const localId = localIdForKey;
const message = (id: string, title: string): StoredDoc =>
  ({ _id: id, _creationTime: 1, channel: "live", title }) as StoredDoc;

type AnyValidator = Validator<any, "required", any>;

/**
 * One construction per builder `convex/values` publishes, keyed by its own name so `Object.keys(v)`
 * is what says the set is complete. Both spellings of a kind are read off these: an instance spells
 * `kind`, its exported JSON spells `type`, and the two disagree on `float64`/`number` and
 * `int64`/`bigint`.
 */
const builders: Record<string, () => GenericValidator> = {
  any: () => v.any(),
  array: () => v.array(v.id("messages")),
  bigint: () => v.bigint(),
  boolean: () => v.boolean(),
  bytes: () => v.bytes(),
  commitTs: () => v.commitTs(),
  float64: () => v.float64(),
  id: () => v.id("messages"),
  int64: () => v.int64(),
  literal: () => v.literal("literal"),
  null: () => v.null(),
  nullable: () => v.nullable(v.id("messages")),
  number: () => v.number(),
  object: () => v.object({ ref: v.id("messages") }),
  optional: () => v.optional(v.id("messages")),
  record: () => v.record(v.string(), v.id("messages")),
  string: () => v.string(),
  union: () => v.union(v.id("messages"), v.null()),
};

/** One construction per kind the walk classifies as holding no id, keyed by that kind. */
const terminalBuilders: Record<string, () => AnyValidator> = {
  any: () => v.any(),
  bigint: () => v.int64(),
  boolean: () => v.boolean(),
  bytes: () => v.bytes(),
  commitTs: () => v.commitTs(),
  float64: () => v.float64(),
  int64: () => v.int64(),
  literal: () => v.literal("literal"),
  null: () => v.null(),
  number: () => v.number(),
  string: () => v.string(),
};

function exportedKind(validator: GenericValidator): string {
  return (validator as unknown as { json: { type: string } }).json.type;
}

/** Mulberry32: a seeded generator, so a failing case names the seed that reproduces it. */
function prng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let mixed = Math.imul(state ^ (state >>> 15), state | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}

function pick<T>(random: () => number, items: readonly T[]): T {
  return items[Math.floor(random() * items.length)]!;
}

const generatedFields = ["alpha", "beta", "a/b", "a~b"];
const generatedKeys = ["one", "two", "x/y", "x~y"];

/**
 * A validator tree drawn from the walk's own closed enumeration, so a kind added there widens this
 * generator instead of leaving it behind.
 */
function generateValidator(random: () => number, depth: number): AnyValidator {
  const kinds =
    depth <= 0
      ? [...validatorIdKinds.terminal, "id"]
      : [...validatorIdKinds.terminal, ...validatorIdKinds.carriesIds];
  const kind = pick(random, kinds);
  const terminal = terminalBuilders[kind];
  if (terminal !== undefined) return terminal();
  switch (kind) {
    case "id":
      return v.id("messages");
    case "array":
      return v.array(generateValidator(random, depth - 1));
    case "record":
      return v.record(v.string(), generateValidator(random, depth - 1));
    // The decoy declares no id, so a value shaped for the first member leaves exactly one id
    // position per path and the ground truth below stays a set of distinct paths.
    case "union":
      return v.union(generateValidator(random, depth - 1), v.null());
    default: {
      const fields = generatedFields.slice(0, 1 + Math.floor(random() * generatedFields.length));
      return v.object(
        Object.fromEntries(fields.map((field) => [field, generateValidator(random, depth - 1)])),
      );
    }
  }
}

/**
 * A value for `validator`, planting a fresh hosted id at every position the validator declares to
 * be one and recording where. Every other leaf is a plain string, so the walk reporting a position
 * the validator did not declare fails as loudly as it missing one.
 */
function generateValue(
  validator: AnyValidator,
  random: () => number,
  path: string,
  planted: Array<{ path: string; table: string; id: string }>,
): unknown {
  const shape = validator as unknown as {
    kind: string;
    tableName?: string;
    fields?: Record<string, AnyValidator>;
    element?: AnyValidator;
    value?: AnyValidator;
    members?: AnyValidator[];
  };
  switch (shape.kind) {
    case "id": {
      const id = hostedId();
      planted.push({ path, table: shape.tableName!, id });
      return id;
    }
    case "object":
      return Object.fromEntries(
        Object.entries(shape.fields!).map(([field, child]) => [
          field,
          generateValue(child, random, `${path}/${pointerPart(field)}`, planted),
        ]),
      );
    case "array":
      return Array.from({ length: Math.floor(random() * 3) }, (_unused, index) =>
        generateValue(shape.element!, random, `${path}/${index}`, planted),
      );
    case "record":
      return Object.fromEntries(
        generatedKeys
          .slice(0, Math.floor(random() * 3))
          .map((key) => [
            key,
            generateValue(shape.value!, random, `${path}/${pointerPart(key)}`, planted),
          ]),
      );
    case "union":
      return generateValue(shape.members![0]!, random, path, planted);
    default:
      return "leaf";
  }
}

const GENERATOR_SEED = 0x5ea3;
const GENERATED_CASES = 150;

function generated(seed: number): {
  validator: AnyValidator;
  value: unknown;
  planted: Array<{ path: string; table: string; id: string }>;
} {
  const random = prng(seed);
  const validator = generateValidator(random, 3);
  const planted: Array<{ path: string; table: string; id: string }> = [];
  return { validator, value: generateValue(validator, random, "", planted), planted };
}

function seeded(seed: number, assert: () => void | Promise<void>): Promise<void> {
  return Promise.resolve()
    .then(assert)
    .catch((error: unknown) => {
      throw new Error(`generator seed ${seed}: ${String(error)}`, { cause: error });
    });
}

describe("id currency across the replication boundary", () => {
  test("law:id-currency — a replicated read publishes no id in the hosted grammar", async () => {
    const spliced = localId("messages", "cur-spliced");
    const projected = localId("messages", "cur-projected");
    const pinned = localId("messages", "cur-pinned");
    const [hostedSpliced, hostedProjected, hostedPinned] = [hostedId(), hostedId(), hostedId()];
    const store = reader(new Map([[spliced, message(spliced, "spliced")]]), new Map(), [
      { localId: spliced, convexId: hostedSpliced },
      { localId: projected, convexId: hostedProjected },
      { localId: pinned, convexId: hostedPinned },
    ]);

    const value = await reconstruct(
      entryOf(
        {
          latest: null,
          rows: [{ _id: hostedProjected, title: "projection" }],
          pinned: hostedPinned,
        },
        [{ path: "/latest", table: "messages", rowId: hostedSpliced }],
        [member(hostedSpliced), member(hostedProjected), member(hostedPinned)],
      ),
      store,
      {
        tables: ["messages"],
        returns: v.object({
          latest: v.any(),
          rows: v.array(v.object({ _id: v.id("messages"), title: v.string() })),
          pinned: v.id("messages"),
        }),
      },
    );

    expect(strings(value).filter(isHostedIdShape)).toEqual([]);
  });

  test("law:id-currency — a local id resolves at a v.id argument with no id mapping present", async () => {
    const store = new SeamStore();
    const id = localId("messages", "cur-resolve");
    store.seedDoc(message(id, "resolved"));
    const r = runner(store);

    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "seam:point",
      { id },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );
    expect((await nextUpdate(updates, 0)) as StoredDoc).toMatchObject({ _id: id });
    expect(errors).toEqual([]);
    off();

    // Wire currency at the same position needs the lookup no mapping here can serve.
    const hostedUpdates: unknown[] = [];
    const hostedOff = r.onUpdate("seam:point", { id: hostedId() }, (value) =>
      hostedUpdates.push(value),
    );
    expect(await nextUpdate(hostedUpdates, 0)).toBeNull();
    hostedOff();
  });
});

describe("the three translation seams", () => {
  // The assertion is on the difference between the two walks, so it inverts in both directions: an
  // object walk that broke the way the record one did would make the two equal and pass.
  test("law:id-seams — a v.id under a v.record is a seam position exactly as one under a v.object", () => {
    const hosted = hostedId();
    expect(validatorIdReferences(v.record(v.string(), v.id("messages")), { ref: hosted })).toEqual(
      validatorIdReferences(v.object({ ref: v.id("messages") }), { ref: hosted }),
    );
  });

  // `Object.keys(v)` is the enumeration's source rather than a list written here, so a builder
  // Convex adds fails this test before it can drift out of the walk.
  test("law:id-seams — the walk classifies every validator kind convex/values can produce", () => {
    expect(Object.keys(builders).sort()).toEqual(Object.keys(v).sort());
    const produced = new Set<string>();
    for (const build of Object.values(builders)) {
      const validator = build();
      produced.add(validator.kind);
      produced.add(exportedKind(validator));
    }
    expect([...produced].sort()).toEqual(
      [...validatorIdKinds.carriesIds, ...validatorIdKinds.terminal].sort(),
    );
  });

  test("law:id-seams — a kind the walk does not classify is a fault, not an empty result", () => {
    expect(() => validatorIdReferences({ kind: "tuple", members: [] }, ["x"])).toThrow(/id seam/);
    expect(() => validatorIdReferences({ type: "set", value: {} }, { a: "x" })).toThrow(/id seam/);
  });

  test("law:id-seams — a v.id validator naming no table mints no reference to one", () => {
    expect(() => validatorIdReferences({ kind: "id" }, hostedId())).toThrow(/naming no table/);
    expect(validatorIdReferences(v.id("messages"), hostedId())).toEqual([
      { path: "", table: "messages" },
    ]);
  });

  // A record key is the pointer segment, not a position a pointer addresses, so no seam can read or
  // splice one. Refusal is the only disposition `law:id-no-widening` leaves.
  test("law:id-seams — a v.record whose keys are v.id is refused rather than walked past", () => {
    const key = hostedId();
    expect(() =>
      validatorIdReferences(v.record(v.id("messages"), v.string()), { [key]: "title" }),
    ).toThrow(/keys are v\.id/);
  });

  test("law:id-seams — a v.id nested under a v.record under a v.object under a v.array is found", () => {
    const hosted = hostedId();
    expect(
      validatorIdReferences(v.array(v.object({ refs: v.record(v.string(), v.id("messages")) })), [
        { refs: { "a/b": hosted } },
      ]),
    ).toEqual([{ path: "/0/refs/a~1b", table: "messages" }]);
  });
});

describe("the read seam", () => {
  test("law:id-seam-reads — a spliced address publishes the referenced row's local id", async () => {
    const id = localId("messages", "read-splice");
    const hosted = hostedId();
    const store = reader(new Map([[id, message(id, "present")]]), new Map(), [
      { localId: id, convexId: hosted },
    ]);
    const value = (await reconstruct(
      entryOf(
        { latest: null },
        [{ path: "/latest", table: "messages", rowId: hosted }],
        [member(hosted)],
      ),
      store,
      { tables: ["messages"] },
    )) as { latest: StoredDoc };
    expect(value.latest._id).toBeLocalId("messages");
    expect(value.latest._id).toBe(id);
  });

  test("law:id-seam-reads — a projection the server could not match whole publishes a local _id", async () => {
    const id = localId("messages", "read-projection");
    const hosted = hostedId();
    const store = reader(new Map(), new Map(), [{ localId: id, convexId: hosted }]);
    const rows = (await reconstruct(
      entryOf([{ _id: hosted, title: "server" }], [], [member(hosted)]),
      store,
      { tables: ["messages"] },
    )) as Array<{ _id: string }>;
    expect(rows[0]!._id).toBeLocalId("messages");
    expect(rows[0]!._id).toBe(id);
  });

  test("law:id-seam-reads — a dirty-deleted row's retained base publishes a local _id", async () => {
    const id = localId("messages", "read-base");
    const hosted = hostedId();
    // The retained base is device-independent, so its body carries the hosted `_id`.
    const store = reader(new Map(), new Map([[id, message(hosted, "base")]]), [
      { localId: id, convexId: hosted },
    ]);
    const value = (await reconstruct(
      entryOf(
        { latest: null },
        [{ path: "/latest", table: "messages", rowId: hosted }],
        [member(hosted)],
      ),
      store,
      { tables: ["messages"] },
    )) as { latest: StoredDoc };
    expect(value.latest._id).toBeLocalId("messages");
    expect(value.latest._id).toBe(id);
  });

  test("law:id-seam-reads — a v.id position the returns validator declares is published local", async () => {
    const id = localId("messages", "read-declared");
    const hosted = hostedId();
    const store = reader(new Map(), new Map(), [{ localId: id, convexId: hosted }]);
    expect(
      await reconstruct(entryOf({ pinned: hosted }, [], [member(hosted)]), store, {
        tables: ["messages"],
        returns: v.object({ pinned: v.id("messages") }),
      }),
    ).toEqual({ pinned: id });
  });

  test("law:id-seam-reads — a v.id position under a v.record is published local", async () => {
    const id = localId("messages", "read-record");
    const hosted = hostedId();
    const store = reader(new Map(), new Map(), [{ localId: id, convexId: hosted }]);
    expect(
      await reconstruct(entryOf({ pinned: hosted }, [], [member(hosted)]), store, {
        tables: ["messages"],
        returns: v.record(v.string(), v.id("messages")),
      }),
    ).toEqual({ pinned: id });
  });

  test("law:id-seam-reads — a v.id nested under a v.record is published local", async () => {
    const id = localIdForKey("messages", "read-nested");
    const hosted = hostedId();
    const store = reader(new Map(), new Map(), [{ localId: id, convexId: hosted }]);
    expect(
      await reconstruct(entryOf([{ refs: { "a/b": hosted } }], [], [member(hosted)]), store, {
        tables: ["messages"],
        returns: v.array(v.object({ refs: v.record(v.string(), v.id("messages")) })),
      }),
    ).toEqual([{ refs: { "a/b": id } }]);
  });

  test("law:id-seam-reads — an address with no local twin leaves the local compute to answer", async () => {
    const store = new SeamStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "seam:feed",
      { channel: "live" },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );
    expect(await nextUpdate(updates, 0)).toEqual({ rows: [], total: 0 });
    const key = await publishedKey(store);

    const id = localId("messages", "read-fallback");
    const gone = hostedId();
    store.seedDoc(message(id, "local"));
    await store.result.write(
      entryOf(
        { rows: [], total: 9 },
        [{ path: "", table: "messages", rowId: gone }],
        [member(gone)],
        key,
      ),
    );
    consumeRemoteTick(tick(["messages"], [key]), r, () => undefined);

    expect(await nextUpdate(updates, 1)).toEqual({ rows: [{ _id: id, title: "local" }], total: 1 });
    expect(errors).toEqual([]);
    off();
  });

  // The other half of the seam's disposition split, unreachable from this file while `entryOf`
  // wrote the pre-ownership bare array: membership present, twin absent. `seam:feed` declares no
  // `returns`, so nothing about the position names a table and only the membership can.
  test("law:id-seam-reads — an inline id the page shipped with no local twin is reported as a desync", async () => {
    const store = new SeamStore();
    const events: EmbeddedEvent[] = [];
    const r = runner(store, events);
    const gone = hostedId();
    const updates: unknown[] = [];
    const off = r.onUpdate("seam:feed", { channel: "live" }, (value) => updates.push(value));

    expect(await nextUpdate(updates, 0)).toEqual({ rows: [], total: 0 });
    const key = await publishedKey(store);
    await store.result.write(
      entryOf({ rows: [{ _id: gone, title: "server" }], total: 1 }, [], [member(gone)], key),
    );
    // The report gate withholds a first failure, so a repeat on the same page is what earns one.
    for (let evaluation = 0; evaluation < 2; evaluation += 1) {
      consumeRemoteTick(tick(["messages"], [key]), r, () => undefined);
      r.invalidate(["messages"], "remote");
      await new Promise((resolve) => setTimeout(resolve, 25));
    }

    await vi.waitFor(
      () => {
        const reported = events.some(
          (event) =>
            event.type === "remote" &&
            event.error ===
              `EMBEDDED_DESYNC: retained result references unmapped id messages/${gone} at /rows/0/_id: storage invariant`,
        );
        if (!reported) throw new Error("expected a desync report");
      },
      { timeout: 1_000 },
    );
    expect(updates).toEqual([{ rows: [], total: 0 }]);
    off();
  });

  test("law:id-seam-reads — translating a read leaves the retained entry's hosted ids in place", async () => {
    const id = localId("messages", "read-entry");
    const hosted = hostedId();
    const store = reader(new Map(), new Map(), [{ localId: id, convexId: hosted }]);
    const entry = entryOf([{ _id: hosted, title: "server" }], [], [member(hosted)]);
    await reconstruct(entry, store, { tables: ["messages"] });
    expect(strings(decodeSkeleton(entry.skeleton))).toContain(hosted);
  });

  test("a query whose v.id argument is an undisclosed hosted id reaches a first evaluation", async () => {
    const store = new SeamStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "seam:echo",
      { id: hostedId() },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );
    await vi.waitFor(
      () => {
        if (updates.length === 0 && errors.length === 0) throw new Error("no first evaluation");
      },
      { timeout: 1_000 },
    );
    off();
    expect(updates.length + errors.length).toBe(1);
  });

  // `law:id-seam-arguments` requires a query whose `returns` declares a `v.id` to be refused at
  // admission when the argument is an undisclosed hosted id, because the read seam cannot translate
  // one and publishing it back is the widening `law:id-no-widening` forbids. `test.fails` because
  // the refusal lands after the handler has already run, as a `returns` rejection naming the value
  // the argument seam just admitted. The wait is bounded and cannot throw, and the sibling above
  // holds that an evaluation arrives at all, so the assertion is the only failure here.
  test.fails("law:id-seam-arguments — an undisclosed hosted id at a v.id argument is refused before the query runs", async () => {
    const store = new SeamStore();
    const r = runner(store);
    const updates: unknown[] = [];
    const errors: unknown[] = [];
    const off = r.onUpdate(
      "seam:echo",
      { id: hostedId() },
      (value) => updates.push(value),
      (error) => errors.push(error),
    );
    const started = getTimerTime();
    while (updates.length === 0 && errors.length === 0 && getTimerTime() - started < 1_000)
      await new Promise((resolve) => setTimeout(resolve, 5));
    off();
    expect(errors.length === 1 && !String(errors[0]).includes("return value")).toBe(true);
  });
});

describe("the argument seam", () => {
  test("law:id-seam-arguments — a disclosed hosted id at a v.id argument is substituted before a mutation runs", async () => {
    const store = new SeamStore();
    const id = localId("messages", "arg-object");
    const hosted = hostedId();
    store.seedDoc(message(id, "mapped"));
    store.seedMapping(id, hosted);
    const r = runner(store);
    resetProbe();
    await r.runMutation("seam:touch", { id: hosted }).catch(() => undefined);
    expect(probe.ids).toEqual([id]);
  });

  test("law:id-seam-arguments — a disclosed hosted id under a v.record is substituted before a mutation runs", async () => {
    const store = new SeamStore();
    const id = localId("messages", "arg-record");
    const hosted = hostedId();
    store.seedDoc(message(id, "mapped"));
    store.seedMapping(id, hosted);
    const r = runner(store);
    resetProbe();
    await r.runMutation("seam:touchRecord", { ids: { a: hosted } }).catch(() => undefined);
    expect(probe.ids).toEqual([id]);
  });

  test("law:id-seam-arguments — a disclosed hosted id nested under a v.record is substituted before a mutation runs", async () => {
    const store = new SeamStore();
    const id = localIdForKey("messages", "arg-nested");
    const hosted = hostedId();
    store.seedDoc(message(id, "mapped"));
    store.seedMapping(id, hosted);
    const r = runner(store);
    resetProbe();
    await r
      .runMutation("seam:touchNested", { groups: [{ refs: { "a/b": hosted } }] })
      .catch(() => undefined);
    expect(probe.ids).toEqual([id]);
  });

  test("law:id-seam-arguments — an undisclosed hosted id under a v.record is refused at mutation admission", async () => {
    const store = new SeamStore();
    const r = runner(store);
    resetProbe();
    await r.runMutation("seam:touchRecord", { ids: { a: hostedId() } }).catch(() => undefined);
    expect(probe.ran).toBe(0);
  });
});

describe("the result seam", () => {
  test("law:id-seam-results — a result id under a v.record is compared exactly as one under a v.object", () => {
    const hosted = hostedId();
    const value = { ref: hosted };
    const asObject = normalizeMutationResult(
      value,
      "mutation-1",
      [],
      [],
      [],
      validatorIdReferences(v.object({ ref: v.id("messages") }), value),
    );
    const asRecord = normalizeMutationResult(
      value,
      "mutation-1",
      [],
      [],
      [],
      validatorIdReferences(v.record(v.string(), v.id("messages")), value),
    );
    expect(asRecord).toEqual(asObject);
  });

  test("law:id-seam-results — a result id nested under a v.record is compared as its v.object twin is", () => {
    const hosted = hostedId();
    const value = [{ refs: { "a/b": hosted } }];
    const normalize = (validator: GenericValidator): unknown =>
      normalizeMutationResult(
        value,
        "mutation-1",
        [],
        [],
        [],
        validatorIdReferences(validator, value),
        { "/0/refs/a~1b": hosted },
      );
    expect(normalize(v.array(v.object({ refs: v.record(v.string(), v.id("messages")) })))).toEqual(
      normalize(v.array(v.object({ refs: v.object({ "a/b": v.id("messages") }) }))),
    );
  });
});

describe("no widening at the seams", () => {
  test("law:id-no-widening — an id a replicated read published can be written back at a v.id argument", async () => {
    const store = new SeamStore();
    const id = localId("messages", "widen-roundtrip");
    const hosted = hostedId();
    store.seedDoc(message(id, "row"));
    store.seedMapping(id, hosted);
    const r = runner(store);

    const updates: unknown[] = [];
    const off = r.onUpdate("seam:feed", { channel: "live" }, (value) => updates.push(value));
    await nextUpdate(updates, 0);
    const key = await publishedKey(store);
    await store.result.write(
      entryOf({ rows: [{ _id: hosted, title: "server" }], total: 1 }, [], [member(hosted)], key),
    );
    consumeRemoteTick(tick([], [key]), r, () => undefined);
    const served = (await nextUpdate(updates, 1)) as { rows: Array<{ _id: string }> };
    off();

    resetProbe();
    await r.runMutation("seam:writeBack", { id: served.rows[0]!._id }).catch(() => undefined);
    expect(probe.ran).toBe(1);
    expect(probe.row).toMatchObject({ _id: id, title: "row" });
  });

  // Refusing the read is a permitted resolution; publishing the hosted id is not. A refusal yields
  // no value, so the surviving assertion is that nothing the application receives is wire currency.
  test("law:id-no-widening — an unmapped id at a declared v.id is not published hosted", async () => {
    const store = reader(new Map(), new Map(), []);
    const pinned = hostedId();
    const value = await reconstruct(entryOf({ pinned }, [], [member(pinned)]), store, {
      tables: ["messages"],
      returns: v.object({ pinned: v.id("messages") }),
    }).catch(() => undefined);
    expect(strings(value).filter(isHostedIdShape)).toEqual([]);
  });

  test("law:id-no-widening — an unmapped id under a v.record is not published hosted", async () => {
    const store = reader(new Map(), new Map(), []);
    const pinned = hostedId();
    const value = await reconstruct(entryOf({ pinned }, [], [member(pinned)]), store, {
      tables: ["messages"],
      returns: v.record(v.string(), v.id("messages")),
    }).catch(() => undefined);
    expect(strings(value).filter(isHostedIdShape)).toEqual([]);
  });
});

describe("the walk over generated validator trees", () => {
  test("law:id-seams — the generator draws from the same closed enumeration the walk dispatches on", () => {
    expect(Object.keys(terminalBuilders).sort()).toEqual([...validatorIdKinds.terminal].sort());
    expect([...validatorIdKinds.carriesIds].sort()).toEqual(
      ["array", "id", "object", "record", "union"].sort(),
    );
  });

  test("law:id-seams — the walk names every id position a generated tree declares and no other", async () => {
    for (let index = 0; index < GENERATED_CASES; index += 1) {
      const seed = GENERATOR_SEED + index;
      await seeded(seed, () => {
        const { validator, value, planted } = generated(seed);
        expect(validatorIdReferences(validator, value)).toEqual(
          planted
            .map(({ path, table }) => ({ path, table }))
            .sort((left, right) => left.path.localeCompare(right.path)),
        );
      });
    }
  });

  test("law:id-no-widening — a generated tree's ids are translated at the read seam or refused, never published hosted", async () => {
    for (let index = 0; index < GENERATED_CASES; index += 1) {
      const seed = GENERATOR_SEED + index;
      await seeded(seed, async () => {
        const { validator, value, planted } = generated(seed);
        const twin = (at: number): string => localIdForIndex("messages", at + 1);
        const mapped = planted.map((position, at) => ({
          localId: twin(at),
          convexId: position.id,
        }));
        const scope = { tables: ["messages"], returns: validator };

        const shipped = planted.map((position) => member(position.id));
        const translated = await reconstruct(
          entryOf(value, [], shipped),
          reader(new Map(), new Map(), mapped),
          scope,
        );
        expect(strings(translated).filter(isHostedIdShape)).toEqual([]);
        for (const [at, position] of planted.entries()) {
          expect(pointerValue(translated, position.path)).toBe(twin(at));
        }

        if (planted.length === 0) return;
        const dropped = Math.floor(prng(seed ^ 0x9e37)() * planted.length);
        const partial = mapped.filter((_unused, at) => at !== dropped);
        const answer = await reconstruct(
          entryOf(value, [], shipped),
          reader(new Map(), new Map(), partial),
          scope,
        ).catch(() => undefined);
        expect(strings(answer).filter(isHostedIdShape)).toEqual([]);
        // Refusal is a permitted resolution and translation is impossible with the twin gone, so
        // the one thing left to exclude is a read that answered with the position quietly emptied.
        const survivor = planted[dropped]!;
        expect(answer === undefined || pointerValue(answer, survivor.path) === twin(dropped)).toBe(
          true,
        );
      });
    }
  });
});

function pointerValue(root: unknown, path: string): unknown {
  if (path === "") return root;
  let current = root;
  for (const raw of path.slice(1).split("/")) {
    if (current === null || typeof current !== "object") return undefined;
    current = (current as Record<string, unknown>)[raw.replaceAll("~1", "/").replaceAll("~0", "~")];
  }
  return current;
}
