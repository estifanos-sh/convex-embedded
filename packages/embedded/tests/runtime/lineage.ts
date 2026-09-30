import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { unbase64 } from "../../src/lib/base64";
import { hashValue } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { CommitMergeWireOp, CommitResult } from "../../src/storage/types";
import { child, component as componentApi, path, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import * as fn from "../testkit/registered";
import { temporaryPath } from "../testkit/runtime";
import { forged, text } from "../testkit/value";

/**
 * An id inside a collaborative value is its row's lineage id (AGENTS.md, "Identity and lifecycle
 * laws"): an offline mutation inserts rows and writes their ids into a list, a set and a nested
 * value; its group holds the ids the device minted. The deployment's replay of the same handler
 * inserts the rows under hosted ids, writes those, and compiles them back to the lineage ids, so
 * it admits the device's bytes as they are. Each side renders the value through its own ids: the
 * device's resolve its rows and its index finds them, and the deployment's name the rows it
 * inserted.
 */

const schema = defineEmbeddedSchema({
  items: replicatedTable({ name: v.string() }).index("by_name", ["name"]),
  boards: replicatedTable({
    doc: e.doc(
      v.object({
        list: v.optional(e.list(v.id("items"))),
        set: v.optional(e.set(v.id("items"))),
        nested: v.optional(v.object({ pick: v.id("items") })),
      }),
    ),
  }),
});

const commit = protocol("commit");
const cut = protocol("cut");
const materialize = protocol("materialize");
const lineages = protocol("lineages");
const hosted = protocol("hosted");
const embedded = defineEmbedded({
  component: componentApi({
    protocol: { commit, cut, materialize, lineages, hosted },
    rows: { changed: child("rows/changed") },
  }),
  schema,
});
const { mutation, query } = embedded.replicated;

type Board = { list?: string[]; set?: string[]; nested?: { pick: string } };

const boards = {
  create: mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("boards", { doc: {} }),
  }),
  /** Inserts one item per name and writes their ids into the board's list, set and pick. */
  fill: mutation({
    args: { id: v.id("boards"), names: v.array(v.string()) },
    handler: async (ctx, { id, names }) => {
      const board = await ctx.db.get(id);
      if (board === null) throw new Error("missing");
      const ids = [];
      for (const name of names) ids.push(await ctx.db.insert("items", { name }));
      const [first] = ids;
      await ctx.db.patch(id, {
        doc: {
          list: [...(board.doc.list ?? []), ...ids],
          set: [...(board.doc.set ?? []), ...ids],
          ...(first === undefined ? {} : { nested: { pick: first } }),
        },
      });
      return null;
    },
  }),
  /** Appends an item the device holds to the board's list. */
  link: mutation({
    args: { id: v.id("boards"), item: v.id("items") },
    handler: async (ctx, { id, item }) => {
      const board = await ctx.db.get(id);
      if (board === null) throw new Error("missing");
      await ctx.db.patch(id, { doc: { ...board.doc, list: [...(board.doc.list ?? []), item] } });
      return null;
    },
  }),
  get: query({
    args: { id: v.id("boards") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
  item: query({
    args: { id: v.id("items") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
  named: query({
    args: { name: v.string() },
    handler: async (ctx, { name }) =>
      (
        await ctx.db
          .query("items")
          .withIndex("by_name", (q) => q.eq("name", name))
          .first()
      )?._id ?? null,
  }),
};

/**
 * The deployment as the replay meets it: the board's admitted groups, the rows it inserted, and
 * the lineage id the replica minted for each, which a commit records.
 */
class Deployment {
  readonly updates: ArrayBuffer[] = [];
  readonly items = new Map<string, { name: string }>();
  readonly lineage = new Map<string, string>();
  #serial = 0;

  /** The board's value as its groups hold it: lineage ids. */
  value(): Board {
    const first = this.updates[0];
    if (first === undefined) return {};
    const frame = Frame.decode(new Uint8Array(first));
    const engine = new FieldEngine(frame.epoch, frame.lineage);
    for (const bytes of this.updates) engine.import(bytes, "doc");
    return forged<Board>(engine.materialize("doc", undefined));
  }

  /** Runs `boards.fill` as its replay: the carried group, the replica's inserts, the commit. */
  async replay(
    carried: readonly CommitMergeWireOp[],
    names: readonly string[],
    localIds: readonly string[],
  ) {
    const committed: ArrayBuffer[] = [];
    const inserted: string[] = [];
    const ctx = {
      auth: { getUserIdentity: async () => null },
      db: {
        get: async (table: string, id?: string) =>
          (id ?? table) === "boards:1" ? { _id: "boards:1", _creationTime: 1, doc: {} } : null,
        insert: async (table: string, value: { name: string }) => {
          this.#serial += 1;
          const id = `${table}:h${this.#serial}`;
          this.items.set(id, value);
          inserted.push(id);
          return id;
        },
        patch: async () => undefined,
        normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
      },
      meta: {
        getFunctionMetadata: async () => ({
          name: "boards:fill",
          componentPath: "",
          type: "mutation" as const,
          visibility: "public" as const,
        }),
        getRequestMetadata: async () => ({ requestId: "request-1" }),
      },
      scheduler: {},
      storage: {},
      runQuery: async (reference: unknown, request: Record<string, unknown>) => {
        const named = path(reference);
        if (named === path(cut)) {
          const frame = Frame.decode(new Uint8Array(forged<ArrayBuffer>(request.update)));
          const engine = new FieldEngine(frame.epoch, frame.lineage);
          for (const bytes of this.updates) engine.import(bytes, "doc");
          const at = engine.at("doc", frame, undefined);
          if (at === undefined) throw new Error("the cut names work the history does not hold");
          return {
            structure: {
              table: at.table,
              placements: at.placements,
              epoch: Number(frame.epoch),
              lineage: frame.lineage.slice().buffer,
            },
            value: at.value,
            scalars: [],
          };
        }
        if (named === path(materialize)) {
          const rows = forged<{ table: string; rowId: string; fields: string[] }[]>(request.rows);
          return rows.map(({ table, rowId }) => ({ table, rowId, values: { doc: this.value() } }));
        }
        if (named === path(lineages)) {
          const rows = forged<{ table: string; id: string }[]>(request.rows);
          return rows.map(({ id }) => this.lineage.get(id) ?? id);
        }
        if (named === path(hosted)) {
          const rows = forged<{ table: string; lineage: string }[]>(request.rows);
          return rows.map(
            ({ lineage }) =>
              [...this.lineage].find(([, minted]) => minted === lineage)?.[0] ?? null,
          );
        }
        return [];
      },
      runMutation: async (reference: unknown, request: Record<string, unknown>) => {
        if (reference !== commit) return null;
        const body = forged<{
          merge: { payload: ArrayBuffer }[];
          lineages?: { ordinal: number; lineage: string }[];
        }>(request.request);
        committed.push(...body.merge.map(({ payload }) => payload));
        for (const { ordinal, lineage } of body.lineages ?? []) {
          const id = inserted[ordinal];
          if (id !== undefined) this.lineage.set(id, lineage);
        }
        return {
          mutationId: "mutation-1",
          outcome: "applied",
          result: null,
          inserts: inserted.map((id, ordinal) => ({ ordinal, table: "items", id })),
          schedules: [],
          uploads: [],
          revisions: [],
          merge: [],
          authoritative: [],
        };
      },
    };
    await fn.invoke(boards.fill, ctx, {
      id: "boards:1",
      names,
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
        resultHash: await hashValue(null),
        mutationTime: 1,
        randomSeed: "seed",
        reads: [],
        inserts: localIds.map((localId, ordinal) => ({
          mutationId: "mutation-1",
          ordinal,
          table: "items",
          localId,
        })),
        schedules: [],
        uploads: [],
        merge: carried.map((op) => ({
          effectId: op.effectId,
          actorId: op.actorId,
          table: op.table,
          rowId: "boards:1",
          field: op.field,
          kind: op.kind,
          payload: unbase64(op.payload).slice().buffer,
          hash: op.hash,
          intent: JSON.parse(op.intentJson),
        })),
        revisionCheckpoints: [],
        afterImages: [],
      },
    });
    for (const bytes of committed) this.updates.push(bytes);
    return committed;
  }
}

test("ids an offline mutation writes into a collaborative value are lineage ids that render on the device and the deployment alike", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const store = await openNativeStore(nativeModule().Store, temporaryPath(`lineage_${run}`));
    await store.setup(schema.analysis.storeSchema);
    const commits: CommitResult[] = [];
    const committing = store.commit.bind(store);
    store.commit = async (batch, options) => {
      const result = await committing(batch, options);
      commits.push(result);
      return result;
    };
    const runner = new LocalRunner({ boards }, store, schema.analysis.storeSchema);
    try {
      const deployment = new Deployment();
      const board = text(await runner.mutation("boards:create", {}));
      for (const op of commits.flatMap((result) => result.mergeOps ?? []))
        deployment.updates.push(unbase64(op.payload).slice().buffer);
      const names = tc.draw(
        gs.arrays(
          gs.text({ alphabet: "abcdefgh", minSize: 1, maxSize: 4 }).map((name) => `n${name}`),
          { minSize: 1, maxSize: 4, unique: true },
        ),
      );
      commits.length = 0;
      await runner.mutation("boards:fill", { id: board, names });
      const ops = commits.flatMap((result) => result.mergeOps ?? []);
      const device = forged<{ doc: Board }>(await runner.query("boards:get", { id: board })).doc;

      // The device renders its own ids: each resolves to its row, and the index finds it.
      expect(device.list).toHaveLength(names.length);
      for (const [index, name] of names.entries()) {
        const id = device.list?.[index];
        expect(forged<{ name: string }>(await runner.query("boards:item", { id })).name).toBe(name);
        expect(await runner.query("boards:named", { name })).toBe(id);
      }
      expect([...(device.set ?? [])].toSorted()).toEqual([...(device.list ?? [])].toSorted());
      expect(device.nested?.pick).toBe(device.list?.[0]);

      // The deployment's replay admits the device's bytes as they are.
      const localIds = device.list ?? [];
      const committed = await deployment.replay(ops, names, localIds);
      expect(committed.map((bytes) => new Uint8Array(bytes))).toEqual(
        ops.map((op) => unbase64(op.payload)),
      );

      // The deployment renders the same value through its ids: each names the row it inserted.
      const held = deployment.value();
      expect(held.list).toEqual(device.list);
      for (const [index, name] of names.entries()) {
        const minted = held.list?.[index] ?? "";
        const row = [...deployment.lineage].find(([, lineage]) => lineage === minted)?.[0];
        expect(row === undefined ? undefined : deployment.items.get(row)?.name).toBe(name);
      }
    } finally {
      await store.close();
    }
  }, settings(10));
}, 300_000);

/** The id a pull gives a row the deployment holds as `hosted`, as the store derives it. */
async function pulledId(table: string, hosted: string): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(`embedded:projection-local-id\u0000${table}\u0000${hosted}`),
  );
  return `${table}|${hex(new Uint8Array(digest).slice(0, 16))}`;
}

test("a row the deployment created is named by its hosted id in a group, and by the id its pull gave it on the device", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const store = await openNativeStore(
      nativeModule().Store,
      temporaryPath(`lineage_hosted_${run}`),
    );
    await store.setup(schema.analysis.storeSchema);
    const commits: CommitResult[] = [];
    const committing = store.commit.bind(store);
    store.commit = async (batch, options) => {
      const result = await committing(batch, options);
      commits.push(result);
      return result;
    };
    const runner = new LocalRunner({ boards }, store, schema.analysis.storeSchema);
    try {
      const name = tc.draw(gs.text({ alphabet: "abcdefgh", minSize: 1, maxSize: 4 }));
      const hostedId = `items${tc.draw(gs.text({ alphabet: "0123456789abcdefghjkmnpqrstvwxyz", minSize: 28, maxSize: 28 }))}`;
      const local = await pulledId("items", hostedId);
      // The item as a pull delivers a row the deployment created: under the id the pull gives it.
      await store.commit(
        {
          deletes: [],
          docWrites: [{ table: "items", id: local, data: { name }, cols: {}, creationTime: 1 }],
          idMappings: [
            {
              table: "items",
              localId: local,
              convexId: hostedId,
              mapping: "mapped",
              createdTime: 1,
              updatedTime: 1,
            },
          ],
        },
        { source: "remote", changes: "omit" },
      );
      const board = text(await runner.mutation("boards:create", {}));
      const updates = commits.flatMap((result) => result.mergeOps ?? []);
      commits.length = 0;
      await runner.mutation("boards:link", { id: board, item: local });
      updates.push(...commits.flatMap((result) => result.mergeOps ?? []));
      // The group names the row by its hosted id ...
      const first = updates[0];
      if (first === undefined) throw new Error("the board's field holds no group");
      const frame = Frame.decode(unbase64(first.payload));
      const engine = new FieldEngine(frame.epoch, frame.lineage);
      for (const op of updates) engine.import(unbase64(op.payload).slice().buffer, "doc");
      expect(forged<Board>(engine.materialize("doc", undefined)).list).toEqual([hostedId]);
      // ... and the device renders it as the id it holds the row under, which resolves.
      const device = forged<{ doc: Board }>(await runner.query("boards:get", { id: board })).doc;
      expect(device.list).toEqual([local]);
      expect(forged<{ name: string }>(await runner.query("boards:item", { id: local })).name).toBe(
        name,
      );
    } finally {
      await store.close();
    }
  }, settings(10));
}, 300_000);
