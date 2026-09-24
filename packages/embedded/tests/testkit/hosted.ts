import { performance } from "node:perf_hooks";
import type { GenericMutationCtx } from "convex/server";
import type { Infer } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import { api } from "../../src/component/_generated/api";
import type { commitRequestValidator, mergeEffectValidator } from "../../src/component/model";
import { Effects } from "../../src/component/merge/effect";
import schema from "../../src/component/schema";
import type { DataModel } from "../../src/component/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash, hashValue } from "../../src/lib/hash";
import { finalLineage, relineage } from "./merge/lineage";

export type Request = Infer<typeof commitRequestValidator>;
export type MergeEffect = Infer<typeof mergeEffectValidator>;
export type Cost = {
  queries: number;
  documentsRead: number;
  bytesRead: number;
  documentsWritten: number;
  bytesWritten: number;
};
export type Address = { table: string; rowId: string; field: string };
export type Witnesses = Extract<
  Extract<Request, { kind: "apply" }>["verification"],
  { kind: "ready" }
>["witnesses"];

const modules = {
  "./_generated/api.ts": () => import("../../src/component/_generated/api"),
  "./crons.ts": () => import("../../src/component/crons"),
  "./protocol.ts": () => import("../../src/component/protocol"),
  "./rev.ts": () => import("../../src/component/rev"),
};
const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

/**
 * `effect` with an unscoped payload carried to the field it is pushed to, a row the deployment
 * created, as its author would have authored it there; a payload naming a field keeps it.
 */
async function scoped(effect: MergeEffect): Promise<MergeEffect> {
  const lineage = await finalLineage(effect.table, effect.rowId, effect.field);
  const payload = relineage(new Uint8Array(effect.payload), lineage).buffer;
  const hash = await bytesHash(payload);
  if (hash === effect.hash) return effect;
  const intent =
    effect.intent.op === "merge" && effect.intent.updateHash === effect.hash
      ? { ...effect.intent, updateHash: hash }
      : effect.intent;
  return { ...effect, payload, hash, intent };
}

/** The embedded component under convex-test, pushed one commit request at a time. */
export class Host {
  readonly convex: TestConvex<typeof schema>;
  #sequence = 0n;

  /** `limits` loosens convex-test's per-execution limits, so a measurement can exceed them. */
  constructor(
    limits: {
      readonly databaseQueries?: number;
      readonly documentsRead?: number;
      readonly bytesRead?: number;
    } = {},
  ) {
    this.convex = convexTest({ schema, modules, transactionLimits: { ...limits } });
  }

  async measure<T>(body: (ctx: GenericMutationCtx<DataModel>) => Promise<T>) {
    return await this.convex.run(async (ctx) => {
      const start = performance.now();
      const result = await body(ctx);
      const ms = performance.now() - start;
      const used = await ctx.meta.getTransactionMetrics();
      const cost: Cost = {
        queries: used.databaseQueries.used,
        documentsRead: used.documentsRead.used,
        bytesRead: used.bytesRead.used,
        documentsWritten: used.documentsWritten.used,
        bytesWritten: used.bytesWritten.used,
      };
      return { result, cost, ms };
    });
  }

  async request(effects: readonly MergeEffect[], witnesses: Witnesses = []): Promise<Request> {
    const merge = await Promise.all(effects.map(scoped));
    this.#sequence += 1n;
    const mutationId = `mutation-${this.#sequence}`;
    return {
      kind: "apply",
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: this.#sequence,
      consumedSeq: this.#sequence - 1n,
      replayId: mutationId,
      fingerprint: await hashValue({ mutationId }),
      logicalFingerprint: await hashValue({ mutationId }),
      runtime,
      tokenHash: await hashValue({ token: Number(this.#sequence) }),
      changes: [],
      verification: { kind: "ready", witnesses },
      settlement: {
        mutationId,
        outcome: "applied",
        result: null,
        inserts: [],
        schedules: [],
        uploads: [],
        revisions: [],
      },
      merge,
    };
  }

  async push(effects: readonly MergeEffect[], witnesses: Witnesses = []) {
    const request = await this.request(effects, witnesses);
    return await this.measure((ctx) => ctx.runMutation(api.protocol.commit, { request }));
  }

  async folds() {
    await this.convex.finishAllScheduledFunctions(() => {});
  }

  /** The encoded cursor of the field's oldest effect. */
  async first(at: Address) {
    return await this.convex.run(async (ctx) => {
      const id = await this.fieldIdIn(ctx, at);
      const effect = await ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
          q.eq("fieldId", id).eq("epoch", 0),
        )
        .first();
      if (effect === null) throw new Error("effect missing");
      return Effects.encode(Effects.cursor(effect));
    });
  }

  async fieldIdIn(ctx: GenericMutationCtx<DataModel>, at: Address) {
    const field = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
    if (field === null) throw new Error("field missing");
    return field._id;
  }

  async fieldId(at: Address) {
    return await this.convex.run(async (ctx) => {
      const field = await ctx.db
        .query("fields")
        .withIndex("by_table_and_rowid_and_field", (q) =>
          q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
        )
        .unique();
      if (field === null) throw new Error("field missing");
      return field._id;
    });
  }
}
