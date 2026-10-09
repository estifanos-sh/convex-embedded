import * as hegel from "@hegeldev/hegel";
import { transactionMetrics } from "../testkit/context";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { FieldEngine, groupId } from "../../src/component/merge/engine";
import { unhex } from "../../src/merge/identity";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { canonicalJson } from "../../src/lib/hash";
import { documentShape } from "../../src/schema/shape";
import { decodeScalarText, Frame } from "../../src/merge/frame";
import type { Intent, MergeKind } from "../../src/component/merge/engine";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { CommitResult } from "../../src/storage/types";
import { child, component as componentApi, path, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { authored, nativeModule, openNativeStore, type AuthoredEffect } from "../testkit/native";
import * as fn from "../testkit/registered";
import { temporaryPath } from "../testkit/runtime";
import { first, forged, text } from "../testkit/value";
import { canonicalMarks, drawRich, type Rich } from "../testkit/rich";
import { Scaling } from "../testkit/scaling";
import { convexOf, drawConvex } from "../testkit/convex";

/**
 * A collaborative field is a column the application's mutation writes with `ctx.db.patch`: the
 * device diffs the written value against the field as the mutation found it and authors the
 * group, and the deployment's replay admits it only as the group the handler's write compiles to
 * against the cut the group's context names.
 */

const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    owner: v.string(),
    body: e.text(),
    outline: e.doc(v.any()),
    plan: e.doc(
      v.object({
        title: v.optional(e.text()),
        items: v.optional(
          e.list(v.object({ label: v.string(), body: v.optional(e.text()), done: v.boolean() })),
        ),
        votes: v.optional(e.count()),
        tags: v.optional(e.set(v.string())),
        note: v.optional(v.string()),
        content: v.optional(e.text({ marks: true })),
        order: v.optional(e.list(v.string())),
        values: v.optional(e.list(v.any())),
        cell: v.optional(e.cell(v.any())),
        blocks: v.optional(
          e.tree(
            v.object({
              label: v.string(),
              body: v.optional(e.text()),
              content: v.optional(e.text({ marks: true })),
            }),
          ),
        ),
      }),
    ),
    votes: e.count(),
    tags: e.set(v.string()),
    content: e.text({ marks: true }),
    anything: e.set(v.any()),
  }),
});

const commit = protocol("commit");
const cut = protocol("cut");
const materialize = protocol("materialize");
const embedded = defineEmbedded({
  component: componentApi({
    protocol: { commit, cut, materialize },
    rows: { changed: child("rows/changed") },
  }),
  schema,
});
const { mutation } = embedded.replicated;

const valuesValidator = v.object({
  body: v.optional(v.string()),
  votes: v.optional(v.number()),
  tags: v.optional(v.array(v.string())),
  outline: v.optional(v.record(v.string(), v.string())),
  owner: v.optional(v.string()),
});

const docs = {
  create: mutation({
    args: {},
    handler: async (ctx) =>
      await ctx.db.insert("docs", {
        owner: "o",
        body: "",
        outline: {},
        plan: {},
        votes: 0,
        tags: [],
        content: { text: "", marks: [] },
        anything: [],
      }),
  }),
  write: mutation({
    args: { id: v.id("docs"), values: valuesValidator, fail: v.boolean() },
    handler: async (ctx, { id, values, fail }) => {
      await ctx.db.patch(id, values);
      if (fail) throw new Error("refused by the application");
      return null;
    },
  }),
  append: mutation({
    args: { id: v.id("docs"), text: v.string() },
    handler: async (ctx, { id, text }) => {
      const doc = await ctx.db.get(id);
      if (doc === null) throw new Error("missing");
      await ctx.db.patch(id, { body: doc.body + text, votes: doc.votes + 1 });
      const after = await ctx.db.get(id);
      return after?.body ?? null;
    },
  }),
  rich: mutation({
    args: { id: v.id("docs"), content: v.any() },
    handler: async (ctx, { id, content }) => {
      await ctx.db.patch(id, { content });
      return null;
    },
  }),
  seeded: mutation({
    args: { outline: v.any(), anything: v.array(v.any()) },
    handler: async (ctx, { outline, anything }) =>
      await ctx.db.insert("docs", {
        owner: "o",
        body: "",
        outline,
        plan: {},
        votes: 0,
        tags: [],
        content: { text: "", marks: [] },
        anything,
      }),
  }),
  insertPlan: mutation({
    args: { plan: v.any(), after: v.optional(v.any()) },
    handler: async (ctx, { plan, after }) => {
      const id = await ctx.db.insert("docs", {
        owner: "o",
        body: "",
        outline: {},
        plan,
        votes: 0,
        tags: [],
        content: { text: "", marks: [] },
        anything: [],
      });
      if (after !== undefined) await ctx.db.patch(id, { plan: after });
      return id;
    },
  }),
  values: mutation({
    args: {
      id: v.id("docs"),
      outline: v.any(),
      anything: v.array(v.any()),
      values: v.array(v.any()),
      cell: v.any(),
    },
    handler: async (ctx, { id, outline, anything, values, cell }) => {
      await ctx.db.patch(id, { outline, anything, plan: { values, cell } });
      return null;
    },
  }),
  plan: mutation({
    args: { id: v.id("docs"), plan: v.any() },
    handler: async (ctx, { id, plan }) => {
      await ctx.db.patch(id, { plan });
      return null;
    },
  }),
  get: embedded.replicated.query({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
};

type Values = {
  body?: string;
  votes?: number;
  tags?: string[];
  outline?: Record<string, string>;
  owner?: string;
};

/** A device runtime over a native store, with every commit's authored effects kept. */
async function device(name: string) {
  const store = await openNativeStore(nativeModule().Store, temporaryPath(name));
  const layout = schema.analysis.storeSchema;
  await store.setup(layout);
  const commits: Array<CommitResult & { mergeOps: AuthoredEffect[] }> = [];
  const seen = new Set<string>();
  const committing = store.commit.bind(store);
  store.commit = async (batch, options) => {
    const result = await committing(batch, options);
    commits.push({ ...result, mergeOps: authored(store, batch, seen) });
    return result;
  };
  const runner = new LocalRunner({ docs }, store, layout);
  const id = text(await runner.mutation("docs:create", {}));
  const history = new History(commits.flatMap((result) => result.mergeOps ?? []));
  commits.length = 0;
  return { runner, commits, id, history, store };
}

/** Each field's admitted history, as the deployment holds it: what a replay's cut is read from. */
class History {
  readonly #updates = new Map<string, ArrayBuffer[]>();

  constructor(ops: readonly AuthoredEffect[]) {
    this.add(ops);
  }

  add(ops: readonly AuthoredEffect[]): void {
    for (const op of ops) {
      const updates = this.#updates.get(op.field) ?? [];
      updates.push(op.payload.slice().buffer);
      this.#updates.set(op.field, updates);
    }
  }

  /** Each field's value as the deployment holds it now, as `protocol.materialize` answers. */
  current(request: {
    rows: { table: string; rowId: string; fields: string[]; shapes?: Record<string, unknown> }[];
  }) {
    return request.rows.map(({ table, rowId, fields, shapes }) => ({
      table,
      rowId,
      values: Object.fromEntries(
        fields.map((field) => {
          const kind = KINDS[field] ?? "text";
          const updates = this.#updates.get(field) ?? [];
          const first = updates[0];
          if (first === undefined) return [field, undefined];
          const frame = Frame.decode(new Uint8Array(first));
          const engine = new FieldEngine(frame.lineage);
          for (const bytes of updates) engine.import(bytes, kind);
          return [field, engine.materialize(kind, shapes?.[field])];
        }),
      ),
    }));
  }

  /** The cut `update`'s group was authored from, or the field as it stands when there is none. */
  cut(
    field: string,
    kind: MergeKind,
    update: ArrayBuffer | undefined,
    indexes: readonly number[],
    shape?: unknown,
  ) {
    const updates = this.#updates.get(field) ?? [];
    const named = update ?? updates[0];
    const frame = update === undefined ? undefined : Frame.decode(new Uint8Array(update));
    const lineage =
      named === undefined ? new Uint8Array(32) : Frame.decode(new Uint8Array(named)).lineage;
    const engine = new FieldEngine(lineage);
    for (const bytes of updates) engine.import(bytes, kind);
    const at = engine.at(kind, frame, shape);
    if (at === undefined) throw new Error("the cut names work the history does not hold");
    return {
      ...(kind === "doc" || shape !== undefined
        ? {
            structure: {
              table: at.table,
              placements: at.placements,
              carried: at.carried,
              lineage: lineage.slice().buffer,
            },
          }
        : {}),
      value: at.value,
      scalars: indexes.map((index) => {
        const scalar = at.scalars[index];
        const bytes = scalar === undefined ? undefined : decodeScalarText(scalar);
        return bytes === undefined ? null : bytes.slice().buffer;
      }),
    };
  }
}

type Effect = {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: string;
  payload: ArrayBuffer;
  hash: string;
  intent: unknown;
};

const KINDS: Record<string, MergeKind> = {
  body: "text",
  outline: "doc",
  plan: "doc",
  content: "text",
  votes: "count",
  tags: "set",
  anything: "set",
};

const HOSTED = "docs:1";
const ROW = {
  _id: HOSTED,
  _creationTime: 1,
  owner: "o",
  body: "",
  outline: {},
  votes: 0,
  tags: [],
  content: { text: "", marks: [] },
  anything: [],
};

/** The hosted row with the copy of every field `history` holds, as the field renders now. */
const held = (history: History): Record<string, unknown> => {
  const [current] = history.current({
    rows: [
      {
        table: "docs",
        rowId: HOSTED,
        fields: Object.keys(KINDS),
        shapes: { content: { kind: "text", marks: true } },
      },
    ],
  });
  const copies = Object.entries(current?.values ?? {}).filter(([, value]) => value !== undefined);
  return { ...ROW, ...Object.fromEntries(copies) };
};

const effects = (ops: readonly AuthoredEffect[]): Effect[] =>
  ops.map((op) => ({
    effectId: op.effectId,
    actorId: op.actorId,
    table: op.table,
    rowId: HOSTED,
    field: op.field,
    kind: op.kind,
    payload: op.payload.slice().buffer,
    hash: op.hash,
    intent: JSON.parse(op.intentJson ?? "null"),
  }));

/** The deployment's run of a replayed mutation: its commit's carried effects, or its refusal. */
async function replay(
  registered: unknown,
  args: Record<string, unknown>,
  carried: readonly Effect[],
  history: History,
  result: unknown = null,
): Promise<Effect[]> {
  const committed: Effect[] = [];
  const inserted = new Map<string, Record<string, unknown>>();
  const ctx = {
    auth: { getUserIdentity: async () => null },
    db: {
      // The row keeps each collaborative field's rendered copy, as the deployment's does.
      get: async (_table: string, id?: string) =>
        (id ?? _table) === HOSTED ? held(history) : (inserted.get(id ?? _table) ?? null),
      insert: async (table: string, value: Record<string, unknown>) => {
        const id = `${table}:${inserted.size + 2}`;
        inserted.set(id, { ...value, _id: id, _creationTime: 1 });
        return id;
      },
      patch: async () => undefined,
      normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    },
    meta: {
      getFunctionMetadata: async () => ({
        name: "docs:write",
        componentPath: "",
        type: "mutation" as const,
        visibility: "public" as const,
      }),
      getRequestMetadata: async () => ({ requestId: "request-1" }),
      getTransactionMetrics: transactionMetrics,
    },
    scheduler: {},
    storage: {},
    runQuery: async (
      reference: unknown,
      request: {
        field: string;
        kind: MergeKind;
        update: ArrayBuffer | undefined;
        indexes: number[];
        shape?: unknown;
      },
    ) =>
      path(reference) === path(cut)
        ? history.cut(request.field, request.kind, request.update, request.indexes, request.shape)
        : path(reference) === path(materialize)
          ? history.current(forged(request))
          : [],
    runMutation: async (reference: unknown, request: { request?: { merge: Effect[] } }) => {
      if (reference !== commit) return null;
      committed.push(...(request.request?.merge ?? []));
      return {
        mutationId: "mutation-1",
        outcome: "applied",
        result: null,
        inserts: [],
        schedules: [],
        uploads: [],
        merge: [],
        authoritative: [],
      };
    },
  };
  await fn.invoke(registered, ctx, {
    ...args,
    embeddedReplay: {
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: 1n,
      consumedSeq: 0n,
      mutationId: "mutation-1",
      replayId: "replay-1",
      logicalFingerprint: "fingerprint",
      runtime: {
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
        schemaHash: "s",
      },
      mutationTime: 1,
      randomSeed: "seed",
      reads: [],
      inserts: [],
      schedules: [],
      uploads: [],
      merge: carried,
      revisionCheckpoints: [],
      afterImages: [],
    },
  });
  return committed;
}

const word = gs
  .arrays(gs.sampledFrom(["a", "b", " ", "é", "😀"]), { maxSize: 8 })
  .map((scalars: string[]) => scalars.join(""));

/** A patch: some fields, each a fresh value or an edit of the value the device holds. */
function drawValues(tc: hegel.TestCase, held: Required<Values>): Values {
  const values: Values = {};
  if (tc.draw(gs.booleans())) {
    const scalars = Array.from(held.body);
    const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
    const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
    values.body = tc.draw(gs.booleans())
      ? scalars.toSpliced(index, remove, ...Array.from(tc.draw(word))).join("")
      : tc.draw(word);
  }
  if (tc.draw(gs.booleans()))
    values.votes = held.votes + tc.draw(gs.integers({ minValue: -3, maxValue: 3 }));
  if (tc.draw(gs.booleans()))
    values.tags = tc.draw(gs.arrays(gs.sampledFrom(["x", "y", "z"]), { maxSize: 3 }));
  if (tc.draw(gs.booleans()))
    values.outline = Object.fromEntries(
      tc.draw(gs.arrays(gs.tuples(gs.sampledFrom(["k", "l"]), word), { maxSize: 2 })),
    );
  if (tc.draw(gs.booleans())) values.owner = tc.draw(word);
  return values;
}

const canonical = (tags: readonly string[]) => [...new Set(tags)].toSorted();

test("drawn patches: the device reads what it wrote, authors one group per changed field, a refused one lands nothing, and every group replays byte for byte", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_law.db");
    const held: Required<Values> = { body: "", votes: 0, tags: [], outline: {}, owner: "o" };
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 5 }));
    for (let step = 0; step < steps; step += 1) {
      const values = drawValues(tc, held);
      const fail = tc.draw(gs.booleans());
      const before = commits.length;
      const ran = runner.mutation("docs:write", { id, values, fail });
      if (fail) {
        await expect(ran).rejects.toThrow("refused by the application");
        expect(commits.length).toBe(before);
        continue;
      }
      await ran;
      const changed = (["body", "outline", "votes", "tags"] as const).filter((field) => {
        const value = values[field];
        if (value === undefined) return false;
        if (field === "tags")
          return (
            JSON.stringify(canonical(held.tags)) !== JSON.stringify(canonical(values.tags ?? []))
          );
        return JSON.stringify(value) !== JSON.stringify(held[field]);
      });
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      expect(ops.map((op) => op.field).toSorted()).toEqual([...changed].toSorted());
      const replayed = await replay(
        docs.write,
        { id: HOSTED, values, fail: false },
        effects(ops),
        history,
      );
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
      Object.assign(held, values);
      const row = forged<Record<string, unknown>>(await runner.query("docs:get", { id }));
      expect(row.body).toBe(held.body);
      expect(row.votes).toBe(held.votes);
      expect(row.outline).toEqual(held.outline);
      expect(canonical(forged<string[]>(row.tags))).toEqual(canonical(held.tags));
      expect(row.owner).toBe(held.owner);
    }
  }, settings(30));
}, 300_000);

test("a read-then-write replays against the cut its group was authored from, and reads its own write", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_append.db");
    let body = "";
    for (let step = 0; step < tc.draw(gs.integers({ minValue: 1, maxValue: 4 })); step += 1) {
      const typed = tc.draw(word);
      const before = commits.length;
      const read = await runner.mutation("docs:append", { id, text: typed });
      body += typed;
      expect(read).toBe(body);
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      const replayed = await replay(
        docs.append,
        { id: HOSTED, text: typed },
        effects(ops),
        history,
        body,
      );
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
    }
  }, settings(20));
}, 300_000);

test("a carried group the handler's write does not compile to is refused as a merge effect", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_forge.db");
    const written = tc.draw(word.filter((value: string) => value !== ""));
    const claimed = tc.draw(word.filter((value: string) => value !== written));
    await runner.mutation("docs:write", { id, values: { body: written }, fail: false });
    const ops = commits.flatMap((result) => result.mergeOps ?? []);
    const refusal = await replay(
      docs.write,
      { id: HOSTED, values: { body: claimed }, fail: false },
      effects(ops),
      history,
    ).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(refusal).toBeInstanceOf(ConvexError);
    expect(forged<ConvexError<{ code: string }>>(refusal).data.code).toBe("EMBEDDED_MERGE_EFFECT");
  }, settings(20));
}, 300_000);

test("a carried int64 the handler writes as a float, or a float it writes as an int64, is refused, never coerced", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_forge_integer.db");
    const magnitude = tc.draw(gs.integers({ minValue: -1000, maxValue: 1000 }));
    const deviceInteger = tc.draw(gs.booleans());
    const written = deviceInteger ? BigInt(magnitude) : magnitude;
    const claimed = deviceInteger ? magnitude : BigInt(magnitude);
    const empty = { anything: [], values: [], cell: null };
    await runner.mutation("docs:values", { id, outline: { x: written }, ...empty });
    const ops = commits.flatMap((result) => result.mergeOps ?? []);
    const refusal = await replay(
      docs.values,
      { id: HOSTED, outline: { x: claimed }, ...empty },
      effects(ops),
      history,
    ).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(refusal).toBeInstanceOf(ConvexError);
    expect(forged<ConvexError<{ code: string }>>(refusal).data.code).toBe("EMBEDDED_MERGE_EFFECT");
  }, settings(20));
}, 300_000);

test("a replay racing a concurrent group reads the cut its own group was authored from, and both merge", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_race.db");
    const seed = tc.draw(word);
    await runner.mutation("docs:write", { id, values: { body: seed }, fail: false });
    history.add(commits.flatMap((result) => result.mergeOps ?? []));
    commits.length = 0;
    const scalars = Array.from(seed);
    const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
    const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
    const body = scalars.toSpliced(index, remove, ...Array.from(tc.draw(word))).join("");
    await runner.mutation("docs:write", { id, values: { body }, fail: false });
    const ops = commits.flatMap((result) => result.mergeOps ?? []);
    const [op] = ops;
    if (op === undefined) return;
    const own = Frame.decode(op.payload);
    // Another writer's group authored from the same cut: concurrent with the device's.
    const rival = new Frame(
      {
        groupId: groupId(unhex("0f".repeat(16)), 0n),
        authorContextRoot: unhex(own.root),
        lineage: own.lineage,
        witness: own.witness,
      },
      [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("Z") }],
    );
    history.add([{ ...op, payload: rival.bytes }]);
    const replayed = await replay(
      docs.write,
      { id: HOSTED, values: { body }, fail: false },
      effects(ops),
      history,
    );
    expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual([op.payload]);
    history.add(ops);
    const [merged] = history.current({
      rows: [{ table: "docs", rowId: HOSTED, fields: ["body"] }],
    });
    const value = text(merged?.values.body);
    expect(Array.from(value).filter((scalar) => scalar === "Z")).toHaveLength(1);
    expect(value.replace("Z", "")).toBe(body);
  }, settings(30));
}, 300_000);

type Item = { _id?: string; label: string; body?: string; done: boolean };
type Block = { _id?: string; label: string; body?: string; content?: Rich; children: Block[] };
type Plan = {
  title?: string;
  items?: Item[];
  votes?: number;
  tags?: string[];
  note?: string;
  content?: Rich;
  order?: string[];
  blocks?: Block[];
};

/** Every sibling array of a tree, parents before children, as the arrays themselves. */
function arrays(blocks: Block[]): Block[][] {
  const found: Block[][] = [blocks];
  for (let at = 0; at < found.length; at += 1)
    for (const block of found[at] ?? []) found.push(block.children);
  return found;
}

/** A tree edited as an outliner edits one: nodes added, dropped, reparented and reordered. */
function drawBlocks(tc: hegel.TestCase, held: Block[]): Block[] {
  const clone = (blocks: Block[]): Block[] =>
    blocks.map((block) => ({ ...block, children: clone(block.children) }));
  const blocks = clone(held);
  for (let step = tc.draw(gs.integers({ minValue: 0, maxValue: 4 })); step > 0; step -= 1) {
    const siblings = arrays(blocks);
    // Counted from the deepest array, so small draws nest.
    const depth = tc.draw(gs.integers({ minValue: 0, maxValue: siblings.length - 1 }));
    const from = siblings[siblings.length - 1 - depth] ?? blocks;
    const op = tc.draw(gs.sampledFrom(["add", "drop", "move", "edit", "indent"] as const));
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: Math.max(0, from.length - 1) }));
    if (op === "add") {
      from.splice(Math.min(at, from.length), 0, {
        label: tc.draw(word),
        body: tc.draw(word),
        children: [],
      });
      continue;
    }
    const picked = from[at];
    if (picked === undefined) continue;
    if (op === "indent") {
      // An outliner's Tab: the block becomes its previous sibling's last child.
      const parent = from[at - 1];
      if (parent === undefined) continue;
      from.splice(at, 1);
      parent.children.push(picked);
      continue;
    }
    if (op === "drop") from.splice(at, 1);
    else if (op === "edit")
      from[at] = {
        ...picked,
        body: `${picked.body ?? ""}${tc.draw(word)}`,
        content: drawRich(tc, picked.content),
      };
    else {
      from.splice(at, 1);
      const targets = arrays(blocks).filter((list) => !arrays(picked.children).includes(list));
      const into =
        targets[
          targets.length - 1 - tc.draw(gs.integers({ minValue: 0, maxValue: targets.length - 1 }))
        ] ?? blocks;
      into.splice(tc.draw(gs.integers({ minValue: 0, maxValue: into.length })), 0, picked);
    }
  }
  return blocks;
}

/** The next plan a writer makes of the one it read: every nested kind edited, items reordered. */
function drawPlan(tc: hegel.TestCase, held: Plan): Plan {
  const next: Plan = { ...held };
  if (tc.draw(gs.booleans())) {
    const scalars = Array.from(held.title ?? "");
    const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
    const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
    next.title = scalars.toSpliced(index, remove, ...Array.from(tc.draw(word))).join("");
  }
  if (tc.draw(gs.booleans())) {
    let items = [...(held.items ?? [])];
    const steps = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
    for (let step = 0; step < steps; step += 1) {
      const op = tc.draw(gs.sampledFrom(["add", "drop", "move", "edit", "indent"] as const));
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: Math.max(0, items.length - 1) }));
      if (op === "add")
        items.splice(Math.min(at, items.length), 0, {
          label: tc.draw(word),
          body: tc.draw(word),
          done: tc.draw(gs.booleans()),
        });
      else if (items.length === 0) continue;
      else if (op === "drop") items.splice(at, 1);
      else if (op === "move") {
        const [moved] = items.splice(at, 1);
        const to = tc.draw(gs.integers({ minValue: 0, maxValue: items.length }));
        if (moved !== undefined) items.splice(to, 0, moved);
      } else {
        const edited = items[at];
        if (edited !== undefined)
          items[at] = {
            ...edited,
            body: `${edited.body ?? ""}${tc.draw(word)}`,
            done: !edited.done,
          };
      }
    }
    items = items.map((item) => ({ ...item }));
    next.items = items;
  }
  if (tc.draw(gs.booleans()))
    next.votes = (held.votes ?? 0) + tc.draw(gs.integers({ minValue: -2, maxValue: 2 }));
  if (tc.draw(gs.booleans()))
    next.tags = tc.draw(gs.arrays(gs.sampledFrom(["x", "y"]), { maxSize: 2 }));
  if (tc.draw(gs.booleans())) next.note = tc.draw(word);
  if (tc.draw(gs.booleans())) next.content = drawRich(tc, held.content);
  if (tc.draw(gs.booleans())) {
    // A row order list: rows dropped, added and moved, each id held once.
    const order = (held.order ?? []).filter(() => tc.draw(gs.booleans()));
    for (let added = tc.draw(gs.integers({ minValue: 0, maxValue: 3 })); added > 0; added -= 1)
      order.splice(
        tc.draw(gs.integers({ minValue: 0, maxValue: order.length })),
        0,
        `row${tc.draw(gs.integers({ minValue: 0, maxValue: 1_000_000 }))}`,
      );
    if (order.length > 1) {
      const [moved] = order.splice(
        tc.draw(gs.integers({ minValue: 0, maxValue: order.length - 1 })),
        1,
      );
      if (moved !== undefined)
        order.splice(tc.draw(gs.integers({ minValue: 0, maxValue: order.length })), 0, moved);
    }
    next.order = [...new Set(order)];
  }
  if (tc.draw(gs.booleans())) next.blocks = drawBlocks(tc, held.blocks ?? []);
  return next;
}

/** A plan with the `_id`s the engine assigns left out, for comparing what a writer meant. */
const unmarked = (blocks: Block[]): unknown[] =>
  blocks.map(({ _id: _ignored, children, content, ...block }) => ({
    ...block,
    ...(content === undefined ? {} : { content: canonicalMarks(content) }),
    children: unmarked(children),
  }));

const meant = (plan: Plan) => ({
  ...plan,
  ...(plan.blocks === undefined ? {} : { blocks: unmarked(plan.blocks) }),
  ...(plan.content === undefined ? {} : { content: canonicalMarks(plan.content) }),
  ...(plan.items === undefined
    ? {}
    : { items: plan.items.map(({ _id: _ignored, ...item }) => item) }),
  ...(plan.tags === undefined ? {} : { tags: [...new Set(plan.tags)].toSorted() }),
});

test("drawn document patches: nested texts, lists, trees, counts and sets land as written, keep their _ids, and every group replays byte for byte", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_plan.db");
    let held: Plan = {};
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 5 })); step > 0; step -= 1) {
      const plan = drawPlan(tc, held);
      const before = commits.length;
      await runner.mutation("docs:plan", { id, plan });
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      expect(ops.length).toBeLessThanOrEqual(1);
      const replayed = await replay(docs.plan, { id: HOSTED, plan }, effects(ops), history);
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
      const row = forged<{ plan: Plan }>(await runner.query("docs:get", { id }));
      expect(meant(row.plan)).toEqual(meant(plan));
      const kept = new Set(
        (plan.items ?? []).flatMap(({ _id }) => (_id === undefined ? [] : [_id])),
      );
      for (const itemId of kept)
        expect(row.plan.items?.some(({ _id }) => _id === itemId)).toBe(true);
      held = row.plan;
    }
  }, settings(40));
}, 300_000);

test("a carried move or mark the handler's write does not compile to is refused, exactly as the text is", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_forge_move.db");
    const labels = tc.draw(gs.arrays(word, { minSize: 3, maxSize: 5 }));
    await runner.mutation("docs:plan", {
      id,
      plan: {
        items: labels.map((label) => ({ label, done: false })),
        content: { text: labels.join(""), marks: [] },
      },
    });
    history.add(commits.flatMap((result) => result.mergeOps ?? []));
    commits.length = 0;
    const held = forged<{ plan: Plan }>(await runner.query("docs:get", { id })).plan;
    const items = held.items ?? [];
    const moved = [...items.slice(1), ...items.slice(0, 1)];
    const length = Array.from(held.content?.text ?? "").length;
    const marked =
      length === 0
        ? { text: "", marks: [] }
        : {
            text: held.content?.text ?? "",
            marks: [{ from: 0, to: length, key: "bold", value: true }],
          };
    const written = { ...held, items: moved, content: marked };
    await runner.mutation("docs:plan", { id, plan: written });
    const ops = commits.flatMap((result) => result.mergeOps ?? []);
    const claimed = tc.draw(gs.booleans())
      ? { ...written, items }
      : { ...written, content: held.content };
    if (canonicalJson(claimed) === canonicalJson(written)) return;
    const refusal = await replay(
      docs.plan,
      { id: HOSTED, plan: claimed },
      effects(ops),
      history,
    ).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(refusal).toBeInstanceOf(ConvexError);
    expect(forged<ConvexError<{ code: string }>>(refusal).data.code).toBe("EMBEDDED_MERGE_EFFECT");
  }, settings(20));
}, 300_000);

test("a rich text field's patches land as written and replay byte for byte", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_rich.db");
    let held: Rich = { text: "", marks: [] };
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 5 })); step > 0; step -= 1) {
      const content = drawRich(tc, held);
      const before = commits.length;
      await runner.mutation("docs:rich", { id, content });
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      const replayed = await replay(docs.rich, { id: HOSTED, content }, effects(ops), history);
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
      held = forged<{ content: Rich }>(await runner.query("docs:get", { id })).content;
      expect(held).toEqual(canonicalMarks(content));
    }
  }, settings(40));
}, 300_000);

/** A plain-value list as its writer meant it: an object item's engine `_id` left out. */
const items = (list: readonly unknown[]): unknown[] =>
  list.map((item) => {
    if (
      item === null ||
      typeof item !== "object" ||
      Array.isArray(item) ||
      item instanceof ArrayBuffer
    )
      return item;
    const { _id: _ignored, ...rest } = item as Record<string, unknown>;
    return rest;
  });

test("every Convex value round-trips through a document, a set, a list and a cell on the device and the deployment alike, and seeds a row inserted with it", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_values.db");
    // A row inserted with the values seeds its document and its set from them.
    const seedOutline = Object.fromEntries(
      tc
        .draw(gs.arrays(gs.sampledFrom(["x", "y"]), { maxSize: 2 }))
        .map((key) => [key, drawConvex(tc, 2)]),
    );
    const seedMembers = [
      ...new Map(
        tc
          .draw(gs.arrays(gs.just(null), { maxSize: 2 }))
          .map(() => drawConvex(tc, 1))
          .map((member) => [convexOf(member), member]),
      ).values(),
    ];
    const seededId = text(
      await runner.mutation("docs:seeded", { outline: seedOutline, anything: seedMembers }),
    );
    const seeded = forged<{ outline: unknown; anything: unknown[] }>(
      await runner.query("docs:get", { id: seededId }),
    );
    expect(convexOf(seeded.outline)).toBe(convexOf(seedOutline));
    expect(seeded.anything.map(convexOf).toSorted()).toEqual(seedMembers.map(convexOf).toSorted());
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 3 })); step > 0; step -= 1) {
      const outline = Object.fromEntries(
        tc
          .draw(gs.arrays(gs.sampledFrom(["x", "y", "z"]), { maxSize: 3 }))
          .map((key) => [key, drawConvex(tc, 2)]),
      );
      const anything = tc
        .draw(gs.arrays(gs.just(null), { maxSize: 3 }))
        .map(() => drawConvex(tc, 1));
      const members = [...new Map(anything.map((member) => [convexOf(member), member])).values()];
      const values = tc.draw(gs.arrays(gs.just(null), { maxSize: 3 })).map(() => drawConvex(tc, 1));
      const cell = drawConvex(tc, 1);
      const written = { outline, anything: members, values, cell };
      const before = commits.length;
      await runner.mutation("docs:values", { id, ...written });
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      const replayed = await replay(docs.values, { id: HOSTED, ...written }, effects(ops), history);
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
      const row = forged<{
        outline: unknown;
        anything: unknown[];
        plan: { values?: unknown[]; cell?: unknown };
      }>(await runner.query("docs:get", { id }));
      expect(convexOf(row.outline)).toBe(convexOf(outline));
      expect(row.anything.map(convexOf).toSorted()).toEqual(members.map(convexOf).toSorted());
      expect(convexOf(items(row.plan.values ?? []))).toBe(convexOf(values));
      expect(convexOf(row.plan.cell ?? null)).toBe(convexOf(cell));
      const [hosted] = history.current({
        rows: [{ table: "docs", rowId: HOSTED, fields: ["outline", "anything", "plan"] }],
      });
      const held = hosted?.values as {
        outline?: unknown;
        anything?: unknown[];
        plan?: { values?: unknown[]; cell?: unknown };
      };
      expect(convexOf(held.outline ?? {})).toBe(convexOf(outline));
      expect((held.anything ?? []).map(convexOf).toSorted()).toEqual(
        members.map(convexOf).toSorted(),
      );
      expect(convexOf(items(held.plan?.values ?? []))).toBe(convexOf(values));
      expect(convexOf(held.plan?.cell ?? null)).toBe(convexOf(cell));
    }
  }, settings(40));
}, 300_000);

test("a row inserted with a document of every nested kind seeds it whole, alike on the device and the deployment, and a write in the same mutation replaces the seed", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits } = await device("patch_seed_plan.db");
    const plan = drawPlan(tc, {});
    const after = tc.draw(gs.booleans()) ? drawPlan(tc, {}) : undefined;
    const before = commits.length;
    const id = text(await runner.mutation("docs:insertPlan", { plan, after }));
    const seeded = after ?? plan;
    const row = forged<{ plan: Plan }>(await runner.query("docs:get", { id }));
    expect(meant(row.plan)).toEqual(meant(seeded));

    const seeds = commits
      .slice(before)
      .flatMap((result) => result.mergeOps ?? [])
      .filter((op) => op.field === "plan");
    if (Object.keys(seeded).length === 0) {
      expect(seeds).toEqual([]);
      return;
    }
    const [seed] = seeds;
    if (seed === undefined) throw new Error("an inserted document authored no seed");
    expect(seeds).toHaveLength(1);
    const payload = seed.payload;
    const frame = Frame.decode(payload);
    const engine = new FieldEngine(frame.lineage);
    const shape = documentShape(
      {
        mergeFields: schema.analysis.storeSchema.tables.find(({ name }) => name === "docs")
          ?.mergeFields,
      },
      "plan",
    );
    expect(
      await engine.verify(
        { kind: "doc", actorId: seed.actorId, intent: { op: "initialize", value: seeded, shape } },
        payload.slice().buffer,
      ),
    ).toBe("admitted");
    engine.import(payload.slice().buffer, "doc");
    expect(meant(forged<Plan>(engine.materialize("doc", shape)))).toEqual(meant(seeded));

    // The deployment's replay binds the carried seed to the row its run inserts, and hands the
    // component the shape it compiles the seed under.
    const carried = commits
      .slice(before)
      .flatMap((result) => result.mergeOps ?? [])
      .map((op) => ({ ...first(effects([op])), rowId: op.id }));
    const replayed = await replay(docs.insertPlan, { plan, after }, carried, new History([]));
    const [hosted] = replayed.filter((effect) => effect.field === "plan");
    if (hosted === undefined) throw new Error("the replay committed no seed");
    expect(new Uint8Array(hosted.payload)).toEqual(payload);
    expect(
      await new FieldEngine(frame.lineage).verify(
        { kind: "doc", actorId: hosted.actorId, intent: forged<Intent>(hosted.intent) },
        hosted.payload,
      ),
    ).toBe("admitted");
  }, settings(40));
}, 300_000);

/**
 * A document's plain value is bounded by the row it lives in (a Convex document's 1 MiB, `fits`),
 * never by a read's page: a value past a page's bytes is written, written again over a base the
 * device reads back whole, and replayed to the same group on the deployment.
 */
test("a document holding a plain value larger than a read page is written, written again and read whole", async () => {
  await hegel.testAsync(async (tc) => {
    const { runner, commits, id, history } = await device("patch_large.db");
    const large = "v".repeat(tc.draw(gs.integers({ minValue: 270_000, maxValue: 400_000 })));
    for (const key of ["a", "b"]) {
      const written = { outline: { large, key }, anything: [], values: [large], cell: key };
      const before = commits.length;
      await runner.mutation("docs:values", { id, ...written });
      const ops = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
      const replayed = await replay(docs.values, { id: HOSTED, ...written }, effects(ops), history);
      expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
        ops.map((op) => op.payload),
      );
      history.add(ops);
      const row = forged<{ outline: unknown; plan: { values?: unknown[]; cell?: unknown } }>(
        await runner.query("docs:get", { id }),
      );
      expect(row.outline).toEqual({ large, key });
      expect(items(row.plan.values ?? [])).toEqual([large]);
      expect(row.plan.cell).toBe(key);
    }
  }, settings(3));
}, 300_000);

/**
 * A write that removes characters from a text locates every scalar its diff names in one read of
 * the field, as the deployment's cut answers them: how many it removes, or where, never adds a
 * read.
 */
test("a text write locates the scalars it removes in one read however many it removes as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("removed", 4, 12)], { slack: { reads: 2 } });
  await hegel.testAsync(async (tc) => {
    const keep = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    await scaling.check(tc, async (shape) => {
      const removed = shape["removed"] ?? 0;
      const { runner, id, store } = await device(`patch-locates-${removed}-${keep}.db`);
      const body = "x".repeat(removed + keep);
      await runner.mutation("docs:write", { id, values: { body }, fail: false });
      let reads = 0;
      const field = store.merge.field;
      store.merge.field = (at) => {
        const opened = field(at);
        const read = opened.read.bind(opened);
        opened.read = (requests) => {
          reads += 1;
          return read(requests);
        };
        return opened;
      };
      try {
        await runner.mutation("docs:write", {
          id,
          values: { body: "x".repeat(keep) },
          fail: false,
        });
      } finally {
        store.merge.field = field;
      }
      return { reads };
    });
  }, settings(4));
}, 120_000);
