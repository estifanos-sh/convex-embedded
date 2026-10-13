import { asObjectValidator, v } from "convex/values";
import type { GenericId, GenericValidator, PropertyValidators, Value } from "convex/values";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { Meter } from "../component/meter";
import { currentRuntime } from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { EmbeddedDefinitionError } from "../lib/error";
import { Writer } from "../sequence/id";
import { decodeRecord } from "../sequence/op";
import { Allocations } from "./allocation";
import { Bases } from "./bases";
import {
  Envelopes,
  type RecordAnswer,
  recordAnswerValidator,
  type Replay,
  replayValidator,
} from "./batch";
import { Capture, wireChange } from "./capture";
import type { Installation } from "./installation";
import { Inserts } from "./inserts";
import { assertReplicated, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { RevisionCapture } from "./revision";
import { Writes, type Written } from "./writes";

/** The argument a replicated mutation's replay travels under; reserved from applications. */
export const REPLAY_FIELD = "embeddedReplay";

/**
 * A replicated mutation as its builder's implementation receives it: the typed overload has
 * already checked the handler against the definition's validators, so only its presence matters.
 */
export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;

/** Registers one replicated mutation: a hosted function, and the run of a device's record. */
export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as MutationHandler;
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  if (Object.hasOwn(args.fields, REPLAY_FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded mutation argument ${REPLAY_FIELD} is reserved.`);
  }
  const run = new Mutation(installation, handler);
  const registered = base({
    args: args.extend({ [REPLAY_FIELD]: replayValidator.optional() }),
    ...(definition.returns === undefined
      ? {}
      : { returns: v.union(asObjectValidator(definition.returns), recordAnswerValidator) }),
    handler: async (
      ctx: Ctx,
      {
        [REPLAY_FIELD]: replay,
        ...authored
      }: Record<string, unknown> & { [REPLAY_FIELD]?: Replay },
    ) => {
      if (replay === undefined) return await run.hosted(ctx, authored);
      const metadata = await ctx.meta.getFunctionMetadata();
      if (metadata.visibility !== "public") return await run.hosted(ctx, authored);
      assertReplicated(installation.manifest, metadata.name, "mutation");
      return await run.replay(ctx, metadata.name, authored, replay);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
  });
}

/**
 * One replicated mutation's runs on the deployment (AGENTS.md "Fields", protocol §4.2): a hosted
 * run (internal, scheduled, cron, or a call no device made) queues its collaborative writes under
 * each field's hosted writer, and the run of a device's record compiles them against the `B` each
 * field's read stood on, model A deciding merge, Head or none. Plain fields are plain Convex: the
 * run writes them as it goes, and a run that throws writes nothing.
 */
export class Mutation {
  constructor(
    private readonly installation: Installation,
    private readonly handler: MutationHandler,
  ) {}

  /** A run no device made: its collaborative writes queued under each field's hosted writer. */
  async hosted(ctx: Ctx, authored: Record<string, unknown>): Promise<unknown> {
    const { component } = this.installation;
    const source = new Bases(this.installation, (rows) =>
      ctx.runQuery(component.sequencer.hosted, { rows }),
    );
    const capture = new Capture(ctx, this.installation, undefined, source, ctx.db);
    try {
      const result = await this.handler(
        {
          ...ctx,
          db: capture,
          storage: this.#storage(ctx),
          runQuery: replicatedRunQuery(this.installation, capture.lineages, (reference, args) =>
            ctx.runQuery(reference, args),
          ),
          runMutation: new RevisionCapture(capture, ctx, this.installation, null).runMutation,
        },
        authored,
      );
      const writes = await new Writes(capture, source, this.installation).list();
      if (writes.length > 0)
        await ctx.runMutation(component.sequencer.write, { writes: Mutation.#queued(writes) });
      await this.#searched(ctx, capture, writes);
      await this.#fan(ctx, capture);
      return result;
    } catch (error) {
      // A run past a Convex limit is refused typed, naming the limit, as a device's is.
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /**
   * The run of a device's record, once its batch admitted it: the handler runs on the data the
   * records before it left, its collaborative reads answered by `B`, its writes compiled against
   * it, and the record settles with what the run did. A handler that throws writes nothing here,
   * and the batch settles the record refused.
   */
  async replay(
    ctx: Ctx,
    functionName: string,
    authored: Record<string, unknown>,
    replay: Replay,
  ): Promise<RecordAnswer> {
    const { component } = this.installation;
    const { pushed } = replay;
    const runtime = currentRuntime({ contractId: replay.contractId });
    const writer = Writer.replica(replay.deployment, replay.replicaId).bytes.slice().buffer;
    const counter = String(decodeRecord(new Uint8Array(pushed.record)).counter);
    const source = new Bases(
      this.installation,
      (rows) =>
        ctx.runQuery(component.sequencer.ahead, {
          writer,
          rows,
          bases: pushed.bases,
          pending: pushed.pending,
        }),
      replay.ahead,
    );
    const capture = new Capture(ctx, this.installation, undefined, source, ctx.db);
    const schedules = new Allocations(
      pushed.schedules,
      "EMBEDDED_SCHEDULE_EFFECT",
      "Mutation produced missing, reordered, or unexpected scheduled functions.",
    );
    const uploads = new Allocations(
      pushed.uploads,
      "EMBEDDED_UPLOAD_EFFECT",
      "Mutation produced missing, reordered, or unexpected upload URLs.",
    );
    const revisions = new RevisionCapture(capture, ctx, this.installation, {
      revisionCheckpoints: pushed.revisionCheckpoints,
      mutationTime: pushed.mutationTime,
      mutationId: counter,
    });
    await withEntropy(pushed.mutationTime, pushed.randomSeed, () =>
      this.handler(
        {
          ...ctx,
          db: capture,
          runQuery: replicatedRunQuery(this.installation, capture.lineages, (reference, args) =>
            ctx.runQuery(reference, args),
          ),
          runMutation: revisions.runMutation,
          scheduler: {
            runAfter: (delay, reference, ...args) =>
              schedules.noted(ctx.scheduler.runAfter(delay, reference, ...args)),
            runAt: (at, reference, ...args) =>
              schedules.noted(ctx.scheduler.runAt(at, reference, ...args)),
            cancel: (id) => ctx.scheduler.cancel(id),
          },
          storage: {
            ...this.#storage(ctx),
            generateUploadUrl: () => uploads.noted(ctx.storage.generateUploadUrl()),
          },
        },
        authored,
      ),
    );
    schedules.finish();
    uploads.finish();
    revisions.finish();
    const inserts = Inserts.match(pushed.inserts, capture.inserts());
    const writes = await new Writes(capture, source, this.installation).list(inserts.lineages);
    const answered = await ctx.runMutation(component.sequencer.enqueue, {
      writer,
      record: pushed.record,
      push: Envelopes.of(replay.deployment, replay.replicaId, runtime.contractId, {
        ...pushed,
        args: authored,
        functionName,
      }),
      acked: replay.acked,
      writes: Mutation.#queued(writes),
      effects: {
        inserts: inserts.taken.map(({ ordinal, table, id }) => ({ ordinal, table, id })),
        schedules: schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: [...revisions.named()],
      },
      inserted: inserts.taken.flatMap(({ ordinal, table, id, localId }) =>
        localId === undefined ? [] : [{ table, id, ordinal, lineage: localId }],
      ),
    });
    await this.#searched(ctx, capture, writes);
    await this.#fan(ctx, capture);
    return {
      ...answered,
      rows: await Mutation.rows(ctx, this.installation, capture, pushed.written),
    };
  }

  /**
   * The rows a record's answer carries, as the deployment holds them now: each its run wrote, and
   * each its device's run wrote, so the device's optimistic write of a row the deployment's run left
   * as it was settles onto the deployment's row.
   */
  static async rows(
    this: void,
    ctx: Ctx,
    installation: Installation,
    capture: Capture | undefined,
    written: readonly { table: string; rowId: string }[],
  ): Promise<RecordAnswer["rows"]> {
    const changes = capture === undefined ? [] : await capture.changes();
    const seen = new Set(changes.map(({ table, rowId }) => `${table}\u0000${rowId}`));
    for (const { table, rowId } of written) {
      const key = `${table}\u0000${rowId}`;
      if (seen.has(key) || !installation.tableNames.includes(table)) continue;
      seen.add(key);
      const id = ctx.db.normalizeId(table, rowId);
      const row = id === null ? null : await ctx.db.get(table, id);
      changes.push(await wireChange(installation, table, rowId, row));
    }
    return changes;
  }

  /** Each written field as the component queues it. */
  static #queued(writes: readonly Written[]) {
    return writes.map(({ ref, kind, base, written }) => ({
      field: ref,
      ...(kind === undefined ? {} : { kind }),
      ...(base === undefined ? {} : { base }),
      written,
    }));
  }

  /**
   * A searched text's string in its app row, which Convex's own index reads (AGENTS.md "Search"):
   * the value the run wrote, in the run's transaction.
   */
  async #searched(ctx: Ctx, capture: Capture, writes: readonly Written[]): Promise<void> {
    for (const { table, rowId, field, written } of writes) {
      if (this.installation.searched.get(table)?.has(field) !== true) continue;
      const id = ctx.db.normalizeId(table, rowId);
      const text = Mutation.#text(written);
      if (id === null || text === undefined || (await capture.row(table, id)) === null) continue;
      await ctx.db.patch(table, id, { [field]: text });
      capture.patched(table, id, { [field]: text });
    }
  }

  static #text(value: Value): string | undefined {
    if (typeof value === "string") return value;
    if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
    const text = "text" in value ? value.text : undefined;
    return typeof text === "string" ? text : undefined;
  }

  /** Hands the rows the mutation wrote to the fan, which finds the pages they reach. */
  async #fan(ctx: Ctx, capture: Capture): Promise<void> {
    const rows = await capture.changed();
    if (rows.length > 0) await ctx.runMutation(this.installation.component.rows.changed, { rows });
  }

  #storage(ctx: Ctx): MutationCtx["storage"] {
    return {
      generateUploadUrl: () => ctx.storage.generateUploadUrl(),
      getUrl: (id: GenericId<"_storage">) => ctx.storage.getUrl(id),
      getMetadata: (id: GenericId<"_storage">) => ctx.storage.getMetadata(id),
      // A file deleted through a replicated mutation forgets the upload it was bound to, which
      // lasts as long as the file.
      delete: async (id: GenericId<"_storage">) => {
        await ctx.storage.delete(id);
        await ctx.runMutation(this.installation.component.protocol.forget, { storageId: id });
      },
    };
  }
}
