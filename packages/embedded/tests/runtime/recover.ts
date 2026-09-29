import { copyFileSync, readdirSync } from "node:fs";
import { basename, dirname, join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { jsonToConvex, v, type Infer, type JSONValue } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { unbase64 } from "../../src/lib/base64";
import { bytesHash } from "../../src/lib/hash";
import { hex } from "../../src/merge/identity";
import { extractColEntries } from "../../src/runtime/doc";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { CommitMergeWireOp, CommitResult } from "../../src/storage/types";
import { child, component as componentApi, path, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import * as fn from "../testkit/registered";
import { nextUpdate, temporaryPath } from "../testkit/runtime";
import { at, bytes, text } from "../testkit/value";

vi.setConfig({ testTimeout: 600_000 });

/**
 * A write the deployment refused is kept on its device as a revision of each row it wrote: the
 * device lists it through the application's `revisions(table)` offline and reactively, and a
 * restore writes it again as a new write, its plain value through the row and its groups' edits
 * through each field's editor, never by offering the refused bytes again. The deployment's replay
 * of that restore authors the same group from the same revision.
 */

const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    owner: v.string(),
    body: e.text(),
    votes: e.count(),
    link: v.optional(v.id("docs")),
  }),
});
const commit = protocol("commit");
const embedded = defineEmbedded({
  component: componentApi({
    protocol: { commit },
    rows: { changed: child("rows/changed") },
    rev: {
      create: child("rev/create"),
      get: child("rev/get"),
      list: child("rev/list"),
      restore: child("rev/restore"),
      restoreRead: child("rev/restoreRead"),
      remove: child("rev/remove"),
    },
  }),
  schema,
});

const anchorValidator = v.union(
  v.object({ type: v.literal("start") }),
  v.object({ type: v.literal("base"), index: v.number() }),
  v.object({ type: v.literal("insert"), insert: v.number(), offset: v.number() }),
);
const stepValidator = v.union(
  v.object({ op: v.literal("insert"), anchor: anchorValidator, text: v.string() }),
  v.object({ op: v.literal("retract"), index: v.number() }),
);
type Step = Infer<typeof stepValidator>;

const { mutation, query } = embedded.replicated;
const docs = {
  create: mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("docs", { owner: "o", body: "", votes: 0 }),
  }),
  seed: mutation({
    args: { id: v.id("docs"), body: v.string() },
    handler: async (ctx, { id, body }) => {
      await ctx.db.field("docs", id, "body").insert({ at: { type: "start" }, text: body });
      return null;
    },
  }),
  /** One write of a device: text anchored on what the field holds or on its own inserts. */
  write: mutation({
    args: { id: v.id("docs"), steps: v.array(stepValidator), votes: v.int64(), owner: v.string() },
    handler: async (ctx, { id, steps, votes, owner }) => {
      const body = ctx.db.field("docs", id, "body");
      const inserted: Array<Awaited<ReturnType<typeof body.insert>>> = [];
      for (const step of steps) {
        if (step.op === "retract") {
          const located = await body.locate({ index: step.index });
          if (located !== null) await body.retract({ scalars: [{ ...located.id, count: 1 }] });
          continue;
        }
        const { anchor } = step;
        const located = anchor.type === "base" ? await body.locate({ index: anchor.index }) : null;
        const own = anchor.type === "insert" ? inserted[anchor.insert] : undefined;
        const at =
          located !== null
            ? { type: "after" as const, anchor: located.id }
            : own !== undefined && anchor.type === "insert"
              ? {
                  type: "after" as const,
                  anchor: { operationId: own.id, scalarOffset: anchor.offset },
                }
              : { type: "start" as const };
        inserted.push(await body.insert({ at, text: step.text }));
      }
      if (votes !== 0n) await ctx.db.field("docs", id, "votes").add({ delta: votes });
      await ctx.db.patch(id, { owner });
      return null;
    },
  }),
  get: query({ args: { id: v.id("docs") }, handler: async (ctx, { id }) => await ctx.db.get(id) }),
};
const rev = embedded.revisions("docs");
const layout = schema.runtime;
const revisions = layout.tables.find((table) => table.name === "__e_revisions");

type Device = Awaited<ReturnType<typeof open>>;

async function open(file: string) {
  const store = await openNativeStore(nativeModule().Store, file);
  await store.setup(layout);
  const commits: CommitResult[] = [];
  const pushes: Array<Record<string, unknown>> = [];
  const committing = store.commit.bind(store);
  store.commit = async (batch, options) => {
    const result = await committing(batch, options);
    commits.push(result);
    if (options?.source === "local" && options.mutation === "push")
      pushes.push(JSON.parse(options.push.json));
    return result;
  };
  const runner = new LocalRunner({ docs, rev }, store, layout);
  return { runner, store, commits, pushes, file };
}

/** A copy of a closed store's files: a second device holding the same history. */
function copy(file: string, name: string): string {
  const target = temporaryPath(name);
  for (const entry of readdirSync(dirname(file))) {
    if (!entry.startsWith(basename(file))) continue;
    const renamed = entry.replace(basename(file), basename(target));
    copyFileSync(join(dirname(file), entry), join(dirname(target), renamed));
  }
  return target;
}

type Refusal = {
  revId: string;
  origin: "conflict" | "rejected";
  createdAt: number;
  value: { owner: string; link?: string } | undefined;
  groups: Array<{ field: string; kind: string; bytes: ArrayBuffer }>;
};

/** Lists a refused write as the device's store does in the settlement: one revisions row. */
async function list({ runner, store }: Device, rowId: string, refusal: Refusal): Promise<void> {
  if (revisions === undefined) throw new Error("the runtime layout holds the revisions table");
  const data = {
    revId: refusal.revId,
    groupId: "mutation",
    table: "docs",
    rowId,
    origin: refusal.origin,
    status: "retained",
    fingerprint: refusal.revId,
    createdAt: refusal.createdAt,
    deleted: false,
    ...(refusal.value === undefined ? {} : { value: refusal.value }),
    groups: refusal.groups,
  };
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(refusal.revId));
  await store.commit(
    {
      deletes: [],
      docWrites: [
        {
          table: "__e_revisions",
          id: `__e_revisions|${hex(new Uint8Array(digest)).slice(0, 32)}`,
          data,
          cols: extractColEntries(revisions, data),
          creationTime: refusal.createdAt,
        },
      ],
    },
    { source: "remote", changes: "omit" },
  );
  runner.invalidate(["__e_revisions"], "remote");
}

const groupsOf = (ops: readonly CommitMergeWireOp[]) =>
  ops.map((op) => ({ field: op.field, kind: op.kind, bytes: unbase64(op.payload).slice().buffer }));

/** A drawn write: inserts anchored at the start, after a scalar the base holds, or after one of
 * its own earlier inserts, and retractions of base scalars. */
function drawSteps(tc: hegel.TestCase, base: number): Step[] {
  const count = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
  const drawn: Step[] = [];
  const lengths: number[] = [];
  const retracted = new Set<number>();
  for (let step = 0; step < count; step += 1) {
    const kind = tc.draw(gs.sampledFrom(["insert", "insert", "retract"] as const));
    if (kind === "retract") {
      if (base === 0) continue;
      const index = tc.draw(gs.integers({ minValue: 0, maxValue: base - 1 }));
      if (!retracted.has(index)) drawn.push({ op: "retract", index });
      retracted.add(index);
      continue;
    }
    const text = tc.draw(gs.text({ alphabet: "abcxyz", minSize: 1, maxSize: 3 }));
    const choice = tc.draw(gs.sampledFrom(["start", "base", "insert"] as const));
    let anchor: Extract<Step, { op: "insert" }>["anchor"] = { type: "start" };
    if (choice === "base" && base > 0)
      anchor = { type: "base", index: tc.draw(gs.integers({ minValue: 0, maxValue: base - 1 })) };
    if (choice === "insert" && lengths.length > 0) {
      const insert = tc.draw(gs.integers({ minValue: 0, maxValue: lengths.length - 1 }));
      const length = lengths[insert] ?? 1;
      anchor = {
        type: "insert",
        insert,
        offset: tc.draw(gs.integers({ minValue: 0, maxValue: length - 1 })),
      };
    }
    lengths.push(text.length);
    drawn.push({ op: "insert", anchor, text });
  }
  return drawn;
}

/**
 * The deployment's replay of `registered` from its device's push, on a deployment that never held
 * the revision it restores: every revision read is answered from what the push carries.
 */
async function replay(
  registered: unknown,
  args: Record<string, unknown>,
  push: Record<string, unknown>,
  effects: readonly unknown[],
  row: Record<string, unknown>,
): Promise<{ committed: unknown[]; result: unknown }> {
  const committed: unknown[] = [];
  const ctx = {
    auth: { getUserIdentity: async () => null },
    db: {
      get: async (_table: string, id?: string) => ((id ?? _table) === row._id ? { ...row } : null),
      patch: async () => undefined,
      normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    },
    meta: {
      getFunctionMetadata: async () => ({
        name: "rev:restore",
        componentPath: "",
        type: "mutation" as const,
        visibility: "public" as const,
      }),
      getRequestMetadata: async () => ({ requestId: "request-1" }),
    },
    scheduler: {},
    storage: {},
    runQuery: async (reference: unknown) => {
      const named = path(reference) ?? "";
      if (named.endsWith("rev/get")) return null;
      if (named.endsWith("rev/restoreRead")) throw new Error("the deployment holds no revision");
      return [];
    },
    runMutation: async (reference: unknown, request: { request?: { merge: unknown[] } }) => {
      if ((path(reference) ?? "").includes("rev/"))
        throw new Error("the deployment holds no revision to restore");
      if (reference !== commit) return null;
      committed.push(...(request.request?.merge ?? []));
      return {
        mutationId: "mutation-1",
        outcome: "applied",
        result: null,
        inserts: [],
        schedules: [],
        uploads: [],
        revisions: [],
        merge: [],
        authoritative: [],
      };
    },
  };
  const checkpoints = (push.revisionCheckpoints as Array<Record<string, unknown>>).map(
    ({ idPaths: _idPaths, ...checkpoint }) => ({
      ...checkpoint,
      rowId: row._id,
      snapshots: (checkpoint.snapshots as Array<Record<string, unknown>>).map((snapshot) => ({
        ...snapshot,
        bytes: jsonToConvex(snapshot.bytes as JSONValue),
      })),
      revision: jsonToConvex(checkpoint.revision as JSONValue),
    }),
  );
  const result = await fn.invoke(registered, ctx, {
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
      resultHash: push.resultHash,
      mutationTime: 1,
      randomSeed: "seed",
      reads: [],
      inserts: [],
      schedules: [],
      uploads: [],
      merge: effects,
      revisionCheckpoints: checkpoints,
      afterImages: [],
    },
  });
  return { committed, result };
}

const page = { numItems: 64, cursor: null };

describe("a refused write is kept on its device and restored as a new write", () => {
  test("the device lists every refusal it settles, newest first, reactively and offline", async () => {
    await hegel.testAsync(async (tc) => {
      const reader = await open(temporaryPath("recover_list"));
      const id = text(await reader.runner.mutation("docs:create", {}));
      const updates: unknown[] = [];
      const stop = reader.runner.watch(
        "rev:list",
        { where: { id }, paginationOpts: page },
        (value) => updates.push(value),
      );
      try {
        expect(at(await nextUpdate(updates, 0), "page")).toEqual([]);
        const model: Refusal[] = [];
        const count = tc.draw(gs.integers({ minValue: 1, maxValue: 5 }));
        for (let index = 0; index < count; index += 1) {
          const fields = tc.draw(
            gs.arrays(gs.sampledFrom(["body", "votes"] as const), { maxSize: 2, unique: true }),
          );
          const refusal: Refusal = {
            revId: `rev:${index}`,
            origin: tc.draw(gs.sampledFrom(["conflict", "rejected"] as const)),
            createdAt: index + 1,
            value: tc.draw(gs.booleans()) ? { owner: tc.draw(gs.text({ maxSize: 6 })) } : undefined,
            groups: fields.map((field) => ({
              field,
              kind: field === "body" ? "text" : "count",
              bytes: new TextEncoder().encode(tc.draw(gs.text({ minSize: 1, maxSize: 8 }))).slice()
                .buffer,
            })),
          };
          await list(reader, id, refusal);
          model.unshift(refusal);
          const expected = await Promise.all(
            model.map(async (kept) => ({
              revId: kept.revId,
              groupId: "mutation",
              table: "docs",
              rowId: id,
              origin: kept.origin,
              status: "retained",
              createdAt: kept.createdAt,
              deleted: false,
              ...(kept.value === undefined ? {} : { value: kept.value }),
              merge: await Promise.all(
                kept.groups.map(async (group) => ({
                  field: group.field,
                  kind: group.kind,
                  hash: await bytesHash(group.bytes),
                })),
              ),
            })),
          );
          expect(at(await nextUpdate(updates, index + 1), "page")).toEqual(expected);
        }
        const drawn = tc.draw(gs.sampledFrom(model));
        expect(await reader.runner.query("rev:get", { id, revId: drawn.revId })).toMatchObject({
          revId: drawn.revId,
          origin: drawn.origin,
        });
      } finally {
        stop();
        await reader.store.close();
      }
    }, settings(20));
  });

  test("a restore on a device that never held the write leaves the row as the write left it, and the deployment's replay authors the same group", async () => {
    await hegel.testAsync(async (tc) => {
      const origin = await open(temporaryPath("recover_writer"));
      const id = text(await origin.runner.mutation("docs:create", {}));
      const other = text(await origin.runner.mutation("docs:create", {}));
      const base = tc.draw(gs.text({ alphabet: "mnop", maxSize: 5 }));
      if (base !== "") await origin.runner.mutation("docs:seed", { id, body: base });
      await origin.store.close();
      // Both devices hold the same history; only the refused one ever held the write.
      const target = await open(copy(origin.file, "recover_target"));
      const refused = await open(origin.file);
      try {
        const votes = BigInt(tc.draw(gs.integers({ minValue: -3, maxValue: 3 })));
        const owner = tc.draw(gs.text({ alphabet: "qrs", minSize: 1, maxSize: 3 }));
        refused.commits.length = 0;
        await refused.runner.mutation("docs:write", {
          id,
          steps: drawSteps(tc, base.length),
          votes,
          owner,
        });
        const wrote = await refused.runner.query("docs:get", { id });
        const groups = groupsOf(refused.commits.at(-1)?.mergeOps ?? []);
        const keepsValue = tc.draw(gs.booleans());
        const refusal: Refusal = {
          revId: "rev:refused",
          origin: tc.draw(gs.sampledFrom(["conflict", "rejected"] as const)),
          createdAt: 1,
          value: keepsValue ? { owner, link: other } : undefined,
          groups,
        };
        await list(target, id, refusal);
        target.commits.length = 0;
        target.pushes.length = 0;
        const restored = await target.runner.mutation(
          "rev:restore",
          { id, revId: refusal.revId },
          {
            mutationIsFresh: true,
            mutationId: "restore-1",
            pushCall: { fn: "rev:restore", rngSeed: "seed" },
          },
        );
        expect(restored).toMatchObject({ revId: refusal.revId, status: "active" });
        expect(await target.runner.query("rev:get", { id, revId: refusal.revId })).toMatchObject({
          status: "active",
        });
        expect(await target.runner.query("docs:get", { id })).toMatchObject({
          owner: keepsValue ? owner : "o",
          ...(keepsValue ? { link: other } : {}),
          body: at(wrote, "body"),
          votes: at(wrote, "votes"),
        });

        const hosted = "docs:1";
        const effects = (target.commits.at(-1)?.mergeOps ?? []).map((op) => ({
          effectId: op.effectId,
          actorId: op.actorId,
          table: op.table,
          rowId: hosted,
          field: op.field,
          kind: op.kind,
          payload: unbase64(op.payload).buffer,
          hash: op.hash,
          intent: JSON.parse(op.intentJson),
        }));
        expect(effects.map((effect) => effect.field).toSorted()).toEqual(
          groups.map((group) => group.field).toSorted(),
        );
        const [push] = target.pushes;
        if (push === undefined) throw new Error("the restore queues its replay");
        // The push names the local id the value holds, which dispatch maps to its hosted one.
        expect(
          (push.revisionCheckpoints as Array<{ idPaths?: string[] }>).map(
            (checkpoint) => checkpoint.idPaths,
          ),
        ).toEqual([keepsValue ? ["/value/link"] : []]);
        const { committed, result } = await replay(
          rev.restore,
          { id: hosted, revId: refusal.revId },
          push,
          effects,
          { _id: hosted, _creationTime: 1, owner: "o", body: base, votes: 0 },
        );
        expect(result).toMatchObject({ outcome: "applied" });
        expect(committed.map((effect) => new Uint8Array(bytes(at(effect, "payload"))))).toEqual(
          effects.map((effect) => new Uint8Array(effect.payload)),
        );
      } finally {
        await refused.store.close();
        await target.store.close();
      }
    }, settings(20));
  });
});
