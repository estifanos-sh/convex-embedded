import { performance } from "node:perf_hooks";
import type { FunctionArgs, FunctionReturnType, GenericMutationCtx } from "convex/server";
import type { Infer } from "convex/values";
import { convexTest, type TestConvex } from "convex-test";

import { api, internal } from "../../src/component/_generated/api";
import type { Id, TableNames } from "../../src/component/_generated/dataModel";
import { Blobs } from "../../src/component/blob";
import { Arena } from "../../src/component/merge/arena";
import { ClockTrie, Context, Paths } from "../../src/merge/clock";
import { Tree, type TreeRead } from "../../src/component/merge/tree";
import type { commitRequestValidator, mergeEffectValidator } from "../../src/component/model";
import { Effects } from "../../src/component/merge/effect";
import { rootKind } from "../../src/component/merge/engine";
import schema from "../../src/component/schema";
import type { DataModel } from "../../src/component/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash, hashValue } from "../../src/lib/hash";
import { Editor, type FieldKind } from "../../src/merge/editor";
import { Carrier, finalLineage } from "./merge/lineage";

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
  readonly convex: TestConvex<typeof schema> = convexTest({
    schema,
    modules,
    transactionLimits: true,
  });
  #sequence = 0n;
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
    // In order: a carried payload's root resolves against the payloads carried before it.
    const merge: MergeEffect[] = [];
    for (const effect of effects) merge.push(await this.#scoped(effect));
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

  async push(effects: readonly MergeEffect[], witnesses: Witnesses = []) {
    const request = await this.request(effects, witnesses);
    return await this.measure((ctx) => ctx.runMutation(api.protocol.commit, { request }));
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
          scope: { lineage: new Uint8Array(writer.lineage), epoch: BigInt(writer.epoch) },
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

  /**
   * Every fold execution due on the field, run as `protocol.fold` runs them until none is due,
   * each measured under this host's limits.
   */
  async fold(
    at: Address,
    epoch = 0,
    limit = Number.POSITIVE_INFINITY,
  ): Promise<{ read: Cost; write: Cost }[]> {
    const fieldId = await this.fieldId(at);
    const executions: { read: Cost; write: Cost }[] = [];
    while (executions.length < limit) {
      const read = await this.measure((ctx) =>
        ctx.runQuery(internal.protocol.foldRead, { fieldId, epoch }),
      );
      const folded = read.result;
      if (folded === null) return executions;
      const args = await this.#folded(fieldId, epoch, folded);
      const write = await this.measure(async (ctx) =>
        ctx.runMutation(internal.protocol.foldWrite, args),
      );
      if (!write.result) throw new Error("a fold was overtaken");
      executions.push({ read: read.cost, write: write.cost });
    }
    return executions;
  }

  async #folded(
    fieldId: Id<"fields">,
    epoch: number,
    folded: NonNullable<FunctionReturnType<typeof internal.protocol.foldRead>>,
  ) {
    if ("finding" in folded.arena) throw new Error(folded.arena.finding);
    return {
      fieldId,
      epoch,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      from: folded.base?.from ?? 0,
      ...(await Blobs.append(folded.base?.from ?? 0, folded.base?.state, folded.rest)),
      clock: folded.clock,
      arena: folded.arena,
      stood: folded.stood,
    };
  }

  /**
   * Run the field's next fold execution, or its arena rebuild's next step, and kill it inside its
   * transaction once it has written everything, as a process dying before the commit would; false
   * when none is due. Nothing a killed execution wrote commits.
   */
  async kill(at: Address, execution: "fold" | "build"): Promise<boolean> {
    const fieldId = await this.fieldId(at);
    let run: ((ctx: GenericMutationCtx<DataModel>) => Promise<unknown>) | undefined;
    if (execution === "fold") {
      const folded = await this.convex.run((ctx) =>
        ctx.runQuery(internal.protocol.foldRead, { fieldId, epoch: 0 }),
      );
      if (folded !== null) {
        const args = await this.#folded(fieldId, 0, folded);
        run = (ctx) => ctx.runMutation(internal.protocol.foldWrite, args);
      }
    } else {
      const running = await this.convex.run(async (ctx) =>
        ctx.db
          .query("builds")
          .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
          .first(),
      );
      if (running !== null)
        run = (ctx) => ctx.runMutation(internal.protocol.arenaBuild, { fieldId });
    }
    if (run === undefined) return false;
    const killed = "killed before its commit";
    const outcome = await this.convex
      .run(async (ctx) => {
        await run(ctx);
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
      ctx.runQuery(internal.protocol.foldRead, { fieldId, epoch: 0 }),
    );
    return folded === null ? undefined : await this.#folded(fieldId, 0, folded);
  }

  /** Delivers one fold write; whether it wrote. */
  async write(args: FoldWrite): Promise<boolean> {
    return await this.convex.run((ctx) => ctx.runMutation(internal.protocol.foldWrite, args));
  }

  /** Delivers one step of the field's arena rebuild. */
  async step(at: Address): Promise<void> {
    const fieldId = await this.fieldId(at);
    await this.convex.run((ctx) => ctx.runMutation(internal.protocol.arenaBuild, { fieldId }));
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

  /** Every step of the field's arena rebuild, each measured under this host's limits. */
  async rebuild(at: Address, limit = Number.POSITIVE_INFINITY): Promise<Cost[]> {
    const fieldId = await this.fieldId(at);
    const steps: Cost[] = [];
    while (steps.length < limit) {
      const running = await this.convex.run(async (ctx) =>
        ctx.db
          .query("builds")
          .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
          .first(),
      );
      if (running === null) return steps;
      const step = await this.measure((ctx) =>
        ctx.runMutation(internal.protocol.arenaBuild, { fieldId }),
      );
      steps.push(step.cost);
    }
    return steps;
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
   * every page the field holds; `undefined` for a checkpoint without one. Each tree and each slice
   * of the count is read in its own transaction, as a field past one transaction's reads needs.
   */
  async arena(at: Address, epoch = 0) {
    const fieldId = await this.fieldId(at);
    const { root, named, kind } = await this.convex.run(async (ctx) => {
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", epoch),
        )
        .order("desc")
        .take(1);
      const stood = checkpoint?.arena;
      return {
        named: stood,
        root: stood !== undefined && "build" in stood ? stood : undefined,
        kind: (await ctx.db.get("fields", fieldId))?.kind ?? "doc",
      };
    });
    let pages = 0;
    let cursor: string | null = null;
    for (let done = false; !done;) {
      const page = await this.convex.run(async (ctx) =>
        ctx.db
          .query("arenaPages")
          .withIndex("by_fieldid_and_build_and_tree_and_position", (q) => q.eq("fieldId", fieldId))
          .paginate({ numItems: 500, cursor }),
      );
      pages += page.page.length;
      cursor = page.continueCursor;
      done = page.isDone;
    }
    if (root === undefined) return { root: named, pages, live: 0 };
    const tree = async (name: "groups" | "values" | "order" | "root") =>
      new Map(
        await this.convex.run(async (ctx) =>
          (
            await ctx.db
              .query("arenaPages")
              .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
                q.eq("fieldId", fieldId).eq("build", root.build).eq("tree", name),
              )
              .collect()
          ).map((page) => [page.position, page.bytes] as const),
        ),
      );
    const trees = {
      groups: await tree("groups"),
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
    const entries =
      root.values === undefined ? [] : await Tree.entries(root.values, reader(trees.values));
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
        const [, entries]: unknown[] = JSON.parse(new TextDecoder().decode(bytes));
        if (level === 0 || !Array.isArray(entries)) continue;
        for (const entry of entries) {
          if (Array.isArray(entry)) pending.push([level - 1, String(entry[0])]);
        }
      }
    }
    return {
      root,
      pages,
      live: trees.groups.size + trees.values.size + trees.root.size + order,
      records: (await Arena.records(root.groups, reader(trees.groups)))
        .map((record) => ({ ...record, height: record.height.toString() }))
        .toSorted((left, right) => (left.id < right.id ? -1 : 1)),
      values:
        root.values === undefined
          ? undefined
          : await Arena.observations(
              rootKind(kind),
              root.values,
              reader(trees.values),
              await this.#contexts(fieldId),
            ),
    };
  }

  /** Every context the field's groups stood on, read back whole from its stored rows. */
  async #contexts(fieldId: Id<"fields">): Promise<(root: string) => Context> {
    const paths = new Paths();
    const { contexts, nodes } = await this.convex.run(async (ctx) => ({
      contexts: await ctx.db
        .query("contexts")
        .filter((q) => q.eq(q.field("fieldId"), fieldId))
        .collect(),
      nodes: await ctx.db
        .query("clockNodes")
        .filter((q) => q.eq(q.field("fieldId"), fieldId))
        .collect(),
    }));
    for (const { key, body } of nodes) paths.load(key, new Uint8Array(body));
    const byRoot = new Map(
      contexts.map(({ root, trie }) => [
        root,
        Context.of(ClockTrie.stored(new Uint8Array(trie), paths)),
      ]),
    );
    return (root) => {
      const context = byRoot.get(root);
      if (context === undefined) throw new Error(`no context ${root} is stored`);
      return context;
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
