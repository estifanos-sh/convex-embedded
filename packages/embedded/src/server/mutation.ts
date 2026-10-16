import { asObjectValidator, v } from "convex/values";
import type { GenericId, GenericValidator, PropertyValidators } from "convex/values";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { Meter } from "../component/meter";
import { Reads } from "../component/sequenced/reads";
import { currentRuntime } from "../contract/wire";
import { withEntropy } from "../lib/entropy";
import { EmbeddedDefinitionError } from "../lib/error";
import { Writer } from "../sequence/id";
import { decodeRecord } from "../sequence/op";
import { Identities } from "./identities";
import { Allocations } from "./allocation";
import { Bases } from "./bases";
import {
  Envelopes,
  type RecordAnswer,
  recordAnswerValidator,
  type Replay,
  replayValidator,
} from "./batch";
import { Capture } from "./capture";
import type { Installation } from "./installation";
import { Inserts } from "./inserts";
import { assertReplicated, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { RevisionCapture } from "./revision";
import { SearchCopy } from "./search";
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
      const guarded = Meter.guard(ctx);
      if (replay === undefined) return await run.hosted(guarded, authored);
      const metadata = await ctx.meta.getFunctionMetadata();
      if (metadata.visibility !== "public") return await run.hosted(guarded, authored);
      assertReplicated(installation.manifest, metadata.name, "mutation");
      return await run.replay(guarded, metadata.name, authored, replay);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
  });
}

/**
 * One replicated mutation's runs on the deployment (AGENTS.md "Fields", protocol §4.2): a hosted
 * run (internal, scheduled, cron, or a call no device made) places its collaborative writes at
 * each field's head under the field's hosted writer, and the run of a device's record compiles them against the `B` each
 * field's read stood on, model A deciding merge, Head or none. Plain fields are plain Convex: the
 * run writes them as it goes, and a run that throws writes nothing.
 */
export class Mutation {
  constructor(
    private readonly installation: Installation,
    private readonly handler: MutationHandler,
  ) {}

  /** A run no device made: its collaborative writes placed under each field's hosted writer. */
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
          runQuery: replicatedRunQuery(
            this.installation,
            capture.lineages,
            (reference, args, options) => ctx.runQuery(reference, args, options),
          ),
          runMutation: new RevisionCapture(capture, ctx, this.installation, null).runMutation,
        },
        authored,
      );
      const writes = await new Writes(capture, source, this.installation).list();
      if (writes.length > 0)
        await ctx.runMutation(component.sequencer.write, { writes: await this.#queued(writes) });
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
    const writer = Writer.replica(replay.replicaId).bytes.slice().buffer;
    const record = decodeRecord(new Uint8Array(pushed.record));
    const counter = String(record.counter);
    const source = new Bases(
      this.installation,
      (rows) =>
        ctx.runQuery(component.sequencer.ahead, {
          writer,
          rows,
          bases: pushed.bases,
          pending: replay.pending,
          first: replay.first,
          since: record.since,
          counter: Number(counter),
          writes: record.fields.map(({ field }) => new TextDecoder().decode(field)),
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
          runQuery: replicatedRunQuery(
            this.installation,
            capture.lineages,
            (reference, args, options) => ctx.runQuery(reference, args, options),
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
    const identity = await Identities.of(ctx);
    const answered = await ctx.runMutation(component.sequencer.enqueue, {
      writer,
      ...(identity === undefined ? {} : { identity }),
      record: pushed.record,
      root: replay.replicaRoot,
      push: Envelopes.of(replay.deployment, replay.replicaId, runtime.contractId, {
        ...pushed,
        args: authored,
        functionName,
      }),
      acked: replay.acked,
      // A record's `B` may fold every record of its writer from its `since` on, a resolved one
      // included, so no row from there is released while it may be resent.
      released: Math.min(...replay.pending, record.since),
      wake: replay.wake,
      writes: await this.#queued(writes),
      effects: {
        inserts: inserts.taken.map(({ ordinal, table, id }) => ({ ordinal, table, id })),
        schedules: schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: [...revisions.named()],
      },
      inserted: inserts.taken.flatMap(({ ordinal, table, id, localId }) =>
        localId === undefined ? [] : [{ table, id, ordinal, lineage: localId }],
      ),
      stood: Reads.stood(replay.ahead),
    });
    await this.#fan(ctx, capture);
    // The answer discloses only the rows this run of the handler wrote: a row the device's run
    // wrote and this one left as it was is answered by nothing, and its device settles it onto the
    // row its pages hold.
    return { ...answered, rows: await capture.changes() };
  }

  /**
   * Each written field as the component queues it; a field it starts that a search index names
   * with where its sequencer writes the text's copy.
   */
  async #queued(writes: readonly Written[]) {
    const copies = new SearchCopy(this.installation);
    const queued = [];
    for (const written of writes) {
      const { table, rowId, field, ref, kind, base } = written;
      const search = await copies.of(written);
      queued.push({
        field: ref,
        ...(kind === undefined ? {} : { kind }),
        place: { table, rowId, field },
        ...(base === undefined ? {} : { base }),
        written: written.written,
        ...(search === undefined ? {} : { search }),
      });
    }
    return queued;
  }

  /** Hands the rows the mutation wrote to the fan, which finds the pages they reach. */
  /**
   * The pages the run's plain writes reach, dirtied, and the collaborative fields of each row it
   * deleted, detached for collection.
   */
  async #fan(ctx: Ctx, capture: Capture): Promise<void> {
    const { component } = this.installation;
    const rows = await capture.changed();
    if (rows.length > 0) await ctx.runMutation(component.rows.changed, { rows });
    const deleted = await capture.deleted();
    if (deleted.length > 0) await ctx.runMutation(component.sequencer.detach, { rows: deleted });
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
