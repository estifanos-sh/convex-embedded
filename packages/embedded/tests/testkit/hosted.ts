import { performance } from "node:perf_hooks";
import type { FunctionArgs, FunctionReturnType, GenericMutationCtx } from "convex/server";
import type { Infer } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import { api, internal } from "../../src/component/_generated/api";
import type { Id, TableNames } from "../../src/component/_generated/dataModel";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import { View } from "../../src/component/merge/view";
import type { commitRequestValidator, mergeEffectValidator } from "../../src/component/model";
import { Effects } from "../../src/component/merge/effect";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import schema from "../../src/component/schema";
import type { DataModel } from "../../src/component/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash, hashValue } from "../../src/lib/hash";
import { Editor, type FieldKind } from "../../src/merge/editor";
import { Carrier, finalLineage, hostedOf } from "./merge/lineage";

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
export type FoldWrite = FunctionArgs<typeof internal.protocol.foldWrite>;
/** The replica a request names unless it names another. */
const REPLICA = "0123456789abcdef0123456789abcdef";

export type Witnesses = Extract<Request, { kind: "apply" }>["witnesses"];

const modules = {
  "./_generated/api.ts": () => import("../../src/component/_generated/api"),
  "./crons.ts": () => import("../../src/component/crons"),
  "./protocol.ts": () => import("../../src/component/protocol"),
  "./rev.ts": () => import("../../src/component/rev"),
  "./rows.ts": () => import("../../src/component/rows"),
};
const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

/** The embedded component under convex-test, pushed one commit request at a time. */
export class Host {
  readonly #raw: TestConvex<typeof schema> = convexTest({
    schema,
    modules,
    transactionLimits: true,
  });
  /**
   * The component, every direct call of which is followed by a look at the log: collection takes
   * effects below a state image, and a test's whole-log oracle keeps what each call appended.
   */
  readonly convex: TestConvex<typeof schema> = new Proxy(this.#raw, {
    get: (target, property, receiver) => {
      const value: unknown = Reflect.get(target, property, receiver);
      if (typeof value !== "function") return value;
      if (!["run", "mutation", "query", "action"].includes(String(property)))
        return value.bind(target);
      return async (...args: unknown[]) => {
        try {
          return await value.apply(target, args);
        } finally {
          await this.#mirror();
        }
      };
    },
  });
  readonly #sequences = new Map<string, bigint>();
  /** Carries each unscoped payload to the field it is pushed to, in the order it is pushed. */
  readonly #carrier = new Carrier();

  /**
   * `effect` with an unscoped payload carried to the field it is pushed to, a row the deployment
   * created, as its author would have authored it there; a payload naming a field keeps it.
   */
  async #scoped(effect: MergeEffect): Promise<MergeEffect> {
    const lineage = await finalLineage(effect.table, effect.rowId, effect.field);
    const payload = this.#carrier.update(new Uint8Array(effect.payload), lineage).buffer;
    const hash = await bytesHash(payload);
    if (hash === effect.hash) return effect;
    const intent =
      effect.intent.op === "merge" && effect.intent.updateHash === effect.hash
        ? { ...effect.intent, updateHash: hash }
        : effect.intent;
    return { ...effect, payload, hash, intent };
  }

  /** `body` run in one transaction with what it spent, then a look at the log it appended to. */
  async measure<T>(body: (ctx: GenericMutationCtx<DataModel>) => Promise<T>) {
    try {
      return await this.#measured(body);
    } finally {
      await this.#mirror();
    }
  }

  /**
   * `body` run in one transaction with what it spent, and nothing else: a fold measured this way
   * runs with no other transaction between its read and its write.
   */
  async #measured<T>(body: (ctx: GenericMutationCtx<DataModel>) => Promise<T>) {
    return await this.#raw.run(async (ctx) => {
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

  async request(
    effects: readonly MergeEffect[],
    witnesses: Witnesses = [],
    replicaId = REPLICA,
  ): Promise<Request> {
    // In order: a carried payload's root resolves against the payloads carried before it.
    const merge: MergeEffect[] = [];
    for (const effect of effects) merge.push(await this.#scoped(effect));
    const sequence = (this.#sequences.get(replicaId) ?? 0n) + 1n;
    this.#sequences.set(replicaId, sequence);
    const mutationId =
      replicaId === REPLICA ? `mutation-${sequence}` : `${replicaId}:mutation-${sequence}`;
    return {
      kind: "apply",
      replicaId,
      commitSeq: sequence,
      consumedSeq: sequence - 1n,
      replayId: mutationId,
      fingerprint: await hashValue({ mutationId }),
      logicalFingerprint: await hashValue({ mutationId }),
      runtime,
      tokenHash: await hashValue({
        token: replicaId === REPLICA ? Number(sequence) : mutationId,
      }),
      changes: [],
      witnesses,
      settlement: {
        mutationId,
        outcome: "applied",
        result: null,
        inserts: [],
        schedules: [],
        uploads: [],
      },
      merge,
    };
  }

  async push(effects: readonly MergeEffect[], witnesses: Witnesses = [], replicaId = REPLICA) {
    const request = await this.request(effects, witnesses, replicaId);
    return await this.measure((ctx) => ctx.runMutation(api.protocol.commit, { request }));
  }

  /** Every effect the deployment applied, by field, kept here as collection takes the log. */
  readonly #logs = new Map<string, Array<ReturnType<typeof Effects.wire> & { at: bigint }>>();
  #seen = 0;

  async #mirror(): Promise<void> {
    const rows = await this.#raw.run((ctx) =>
      ctx.db
        .query("effects")
        .withIndex("by_creation_time", (q) => q.gt("_creationTime", this.#seen))
        .collect(),
    );
    for (const row of rows) {
      const log = this.#logs.get(row.fieldId) ?? [];
      this.#logs.set(row.fieldId, log);
      log.push({ ...Effects.wire(row), at: Effects.cursor(row) });
      this.#seen = Math.max(this.#seen, row._creationTime);
    }
  }

  /**
   * The field as its whole log renders: every effect the deployment applied, replayed in log order
   * into one engine, whatever collection has taken since. What a test compares the deployment's
   * arena, projection and cuts against.
   */
  logged(fieldId: Id<"fields">, through?: bigint): FieldEngine {
    const effects = this.log(fieldId, through).map(({ bytes }) => bytes);
    const engine = hostedOf(effects);
    for (const bytes of effects) engine.replay(bytes);
    return engine;
  }

  /** The field's whole log as a causal read pages it, through `through` when given. */
  log(fieldId: Id<"fields">, through?: bigint) {
    return (this.#logs.get(fieldId) ?? [])
      .filter(({ at }) => through === undefined || at <= through)
      .map(({ at: _, ...effect }) => effect);
  }

  /**
   * One edit of a field as a mutation no device ran makes it, on the component alone: its hosted
   * writer names the group, the editor builds the plan, and `edit` authors it.
   */
  async edit(at: Address, kind: FieldKind, build: (editor: Editor) => Promise<unknown>) {
    return await this.convex.run(async (ctx) => {
      const request = { ...at, kind };
      const writer = await ctx.runQuery(api.protocol.writer, request);
      const editor = new Editor(kind, {
        open: async () => ({
          group: new Uint8Array(writer.group),
          scope: { lineage: new Uint8Array(writer.lineage) },
        }),
        read: () => Promise.reject(new Error("this edit reads nothing")),
      });
      await build(editor);
      return await ctx.runMutation(api.protocol.edit, {
        ...request,
        plan: editor.plan(),
        group: writer.group,
      });
    });
  }

  async folds() {
    await this.#mirror();
    await this.convex.finishAllScheduledFunctions(() => {});
  }

  /** The encoded cursor of the field's oldest effect. */
  async first(at: Address) {
    return await this.convex.run(async (ctx) => {
      const id = await this.fieldIdIn(ctx, at);
      const effect = await ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", id))
        .first();
      if (effect === null) throw new Error("effect missing");
      return Effects.encode(Effects.cursor(effect));
    });
  }

  /**
   * Every fold execution due on the field, run as `protocol.fold` runs them until none is due,
   * each measured under this host's limits.
   */
  async fold(
    at: Address,
    limit = Number.POSITIVE_INFINITY,
  ): Promise<{ read: Cost; write: Cost }[]> {
    const fieldId = await this.fieldId(at);
    const executions: { read: Cost; write: Cost }[] = [];
    while (executions.length < limit) {
      const read = await this.#measured((ctx) =>
        ctx.runQuery(internal.protocol.foldRead, { fieldId }),
      );
      const folded = read.result;
      if (folded === null) return executions;
      const args = await this.#folded(fieldId, folded);
      const write = await this.#measured(async (ctx) =>
        ctx.runMutation(internal.protocol.foldWrite, args),
      );
      if (!write.result) throw new Error("a fold was overtaken");
      executions.push({ read: read.cost, write: write.cost });
    }
    return executions;
  }

  async #folded(
    fieldId: Id<"fields">,
    folded: NonNullable<FunctionReturnType<typeof internal.protocol.foldRead>>,
  ) {
    return {
      fieldId,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      bytes: folded.bytes,
      effects: folded.effects,
      clock: folded.clock,
      nodes: folded.nodes,
      arena: folded.arena,
    };
  }

  /**
   * Run the field's next fold execution and kill it inside its transaction once it has written
   * everything, as a process dying before the commit would; false when none is due. Nothing a
   * killed execution wrote commits.
   */
  async kill(at: Address): Promise<boolean> {
    const fieldId = await this.fieldId(at);
    const folded = await this.convex.run((ctx) =>
      ctx.runQuery(internal.protocol.foldRead, { fieldId }),
    );
    if (folded === null) return false;
    const args = await this.#folded(fieldId, folded);
    const killed = "killed before its commit";
    const outcome = await this.convex
      .run(async (ctx) => {
        await ctx.runMutation(internal.protocol.foldWrite, args);
        throw new Error(killed);
      })
      .catch((error: unknown) => error);
    if (!(outcome instanceof Error) || !outcome.message.includes(killed)) throw outcome;
    return true;
  }

  /** The arguments of the field's next fold write, read as `protocol.fold` reads them. */
  async next(at: Address): Promise<FoldWrite | undefined> {
    const fieldId = await this.fieldId(at);
    const folded = await this.convex.run((ctx) =>
      ctx.runQuery(internal.protocol.foldRead, { fieldId }),
    );
    return folded === null ? undefined : await this.#folded(fieldId, folded);
  }

  /** Delivers one fold write; whether it wrote. */
  async write(args: FoldWrite): Promise<boolean> {
    return await this.convex.run((ctx) => ctx.runMutation(internal.protocol.foldWrite, args));
  }

  /** Every document of every component table, and every scheduled function, by table. */
  async tables(): Promise<Record<string, unknown[]>> {
    const names = Object.keys(schema.tables).filter((name): name is TableNames =>
      Object.hasOwn(schema.tables, name),
    );
    const held: Record<string, unknown[]> = {};
    for (const table of names) {
      const rows: unknown[] = [];
      let cursor: string | null = null;
      for (let done = false; !done;) {
        const page = await this.convex.run((ctx) =>
          ctx.db.query(table).paginate({ numItems: 500, cursor }),
        );
        rows.push(...page.page);
        cursor = page.continueCursor;
        done = page.isDone;
      }
      held[table] = rows;
    }
    held["_scheduled_functions"] = await this.convex.run((ctx) =>
      ctx.db.system.query("_scheduled_functions").collect(),
    );
    return held;
  }

  /** The scheduled functions that failed, by name. */
  async failed(): Promise<string[]> {
    return await this.convex.run(async (ctx) =>
      (await ctx.db.system.query("_scheduled_functions").collect())
        .filter((job) => job.state.kind === "failed")
        .map((job) => job.name),
    );
  }

  /**
   * The arena the field's newest checkpoint names, read whole and certified — every page checked
   * against the node naming it, and the tree's shape against its entries — beside the count of
   * every page the field holds; `undefined` before the field's first fold. Each tree and each
   * slice of the count is read in its own transaction, as a field past one transaction's reads
   * needs.
   */
  async arena(at: Address) {
    const fieldId = await this.fieldId(at);
    const { root, kind, through } = await this.convex.run(async (ctx) => {
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
        .order("desc")
        .take(1);
      return {
        root: checkpoint?.arena,
        through: checkpoint?.throughCursor,
        kind: (await ctx.db.get("fields", fieldId))?.kind ?? "doc",
      };
    });
    let pages = 0;
    let cursor: string | null = null;
    for (let done = false; !done;) {
      const page = await this.convex.run(async (ctx) =>
        ctx.db
          .query("arenaPages")
          .withIndex("by_fieldid_and_tree_and_until_and_position", (q) => q.eq("fieldId", fieldId))
          .paginate({ numItems: 500, cursor }),
      );
      pages += page.page.filter((held) => held.until === undefined).length;
      cursor = page.continueCursor;
      done = page.isDone;
    }
    if (root === undefined) return { root, through, pages, live: 0 };
    const tree = async (name: "values" | "order" | "root") =>
      new Map(
        await this.convex.run(async (ctx) =>
          (
            await ctx.db
              .query("arenaPages")
              .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
                q.eq("fieldId", fieldId).eq("tree", name).eq("until", undefined),
              )
              .collect()
          ).map((page) => [page.position, page.bytes] as const),
        ),
      );
    const trees = {
      values: await tree("values"),
      order: await tree("order"),
      root: await tree("root"),
    };
    const reader =
      (held: ReadonlyMap<string, ArrayBuffer>): TreeRead =>
      async (ranges) =>
        new Map(
          [...held].filter(([position]) =>
            ranges.some(([first, last]) => position >= first && position <= last),
          ),
        );
    // The order pages each container's top reaches.
    let order = 0;
    const entries = await Tree.entries(root.values, reader(trees.values));
    for (const [key, payload] of entries) {
      const [tag, container]: unknown[] = JSON.parse(key);
      if (tag !== "o" || typeof container !== "string") continue;
      const [top]: unknown[] = JSON.parse(payload);
      const pending: [number, string][] = [[Number(top), "^"]];
      for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
        const [level, at] = next;
        const bytes = trees.order.get(`${container}/${level}/${at}`);
        if (bytes === undefined) throw new Error(`order page ${container}/${level}/${at} missing`);
        order += 1;
        const [, , entries]: unknown[] = JSON.parse(new TextDecoder().decode(bytes));
        if (level === 0 || !Array.isArray(entries)) continue;
        for (const entry of entries) {
          if (Array.isArray(entry)) pending.push([level - 1, String(entry[0])]);
        }
      }
    }
    return {
      root,
      through,
      pages,
      live: trees.values.size + trees.root.size + order,
      // What a hosted read takes from this arena alone: its values index and order.
      values: await new View(root.values, reader(trees.values), reader(trees.order), {
        checkpoint: undefined,
        frames: [],
        heights: new Map(),
        effects: 0,
        bytes: 0,
      }).table(rootKind(kind)),
    };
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
