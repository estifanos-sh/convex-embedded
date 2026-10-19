import { getFunctionName, makeFunctionReference } from "convex/server";
import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import { EntropyStream, withEntropy } from "../lib/entropy";
import { hostedError } from "../lib/error";
import { Writer } from "../sequence/id";
import type { Record as SequencedRecord } from "../sequence/op";
import { Allocations } from "./allocation";
import { Bases } from "./bases";
import type { Join, Ledger, Replay } from "./batch";
import { Capture } from "./capture";
import { applicationName, componentPath } from "./hosted";
import type { Installation } from "./installation";
import { assertReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { MutationCtx } from "./replicated";
import { type MutationRef, RevisionCapture } from "./revision";

/** The argument a replicated mutation's nested call of another travels under; reserved. */
export const JOIN_FIELD = "embeddedJoin";

type Ctx = GenericMutationCtx<GenericDataModel>;
type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;

/** A device's record, as its replay carries it and its bytes decode. */
export interface Replayed {
  readonly replay: Replay;
  readonly record: SequencedRecord;
}

/**
 * A nested call's answer to the run it joined: what it left, its handler's value, and the
 * refusal of that value by the call's return validator.
 */
export interface Joined {
  readonly embeddedJoined: Ledger;
  readonly value: unknown;
  readonly refused?: string;
}

/**
 * One run of a replicated mutation's handler on the deployment (docs/laws/settlement.md): the
 * capture its `ctx.db` writes through, the `B` its collaborative reads stand on, the scheduled
 * functions, upload URLs and revisions it makes, and, for a device's record, the replay's clock
 * and draws. A nested call of another replicated mutation is Convex's own `runMutation`, a
 * subtransaction that commits or rolls back with what it wrote; it joins this run, carrying the
 * run's ledger in and answering it as it leaves it, so the record compiles and settles every
 * write the caller and its nested calls made, and a call that throws leaves the ledger as it was.
 * A join is proven by a row only the run's transaction holds (`component/protocol.ts`), so no call
 * from outside the run can join it.
 */
export class Run {
  readonly capture: Capture;
  readonly source: Bases;
  readonly schedules: Allocations;
  readonly uploads: Allocations;
  readonly revisions: RevisionCapture;
  readonly #stream: EntropyStream | undefined;
  /** Whether this run opened its join, which it then closes; a joined run carries its caller's. */
  readonly #owns: boolean;
  #join: string | undefined;

  constructor(
    private readonly ctx: Ctx,
    private readonly installation: Installation,
    private readonly replayed: Replayed | undefined,
    join?: Join,
  ) {
    const { component } = installation;
    if (replayed === undefined) {
      this.source = new Bases(installation, (rows) =>
        ctx.runQuery(component.sequencer.hosted, { rows }),
      );
    } else {
      const { replay, record } = replayed;
      const { pushed } = replay;
      const writer = Writer.replica(replay.replicaId).bytes.slice().buffer;
      this.source = new Bases(
        installation,
        (rows) =>
          ctx.runQuery(component.sequencer.ahead, {
            writer,
            rows,
            bases: pushed.bases,
            since: record.since,
            counter: record.counter,
            writes: record.fields.map(({ field }) => new TextDecoder().decode(field)),
          }),
        replay.ahead,
      );
    }
    this.capture = new Capture(ctx, installation, undefined, this.source, ctx.db);
    const pushed = replayed?.replay.pushed;
    this.schedules = new Allocations(
      pushed?.schedules ?? [],
      "Mutation produced missing, reordered, or unexpected scheduled functions.",
    );
    this.uploads = new Allocations(
      pushed?.uploads ?? [],
      "Mutation produced missing, reordered, or unexpected upload URLs.",
    );
    this.revisions = new RevisionCapture(
      this.capture,
      ctx,
      installation,
      pushed === undefined || replayed === undefined
        ? null
        : {
            revisionCheckpoints: pushed.revisionCheckpoints,
            mutationTime: pushed.mutationTime,
            mutationId: String(replayed.record.counter),
          },
    );
    this.#owns = join === undefined;
    this.#join = join?.id;
    this.#stream =
      pushed === undefined
        ? undefined
        : join?.entropy === undefined
          ? EntropyStream.seeded(pushed.randomSeed)
          : new EntropyStream(join.entropy);
    if (join !== undefined) this.#take(join.ledger);
  }

  /** What the run has done so far, as a nested call joining it takes it. */
  get ledger(): Ledger {
    return {
      ...this.capture.ledger,
      schedules: this.schedules.list(),
      uploads: this.uploads.list(),
      ...this.revisions.ledger,
    };
  }

  /** Runs `handler` on `authored` with the run's `ctx`, a replay's on its device's clock and draws. */
  async handle(handler: MutationHandler, authored: Record<string, unknown>): Promise<unknown> {
    const run = () => handler(this.#context(), authored);
    if (this.replayed === undefined || this.#stream === undefined) return await run();
    return await withEntropy(this.replayed.replay.pushed.mutationTime, this.#stream, run);
  }

  /** Ends the run's join, which no nested call may join once the run's handler has returned. */
  async close(): Promise<void> {
    if (!this.#owns || this.#join === undefined) return;
    await this.ctx.runMutation(this.installation.component.protocol.leave, { id: this.#join });
    this.#join = undefined;
  }

  #take(ledger: Ledger): void {
    this.capture.take(ledger);
    this.schedules.take(ledger.schedules);
    this.uploads.take(ledger.uploads);
    this.revisions.take(ledger);
  }

  #context(): MutationCtx {
    const { ctx, installation } = this;
    const queries = replicatedRunQuery(
      installation,
      this.capture.lineages,
      (reference, args, options) => ctx.runQuery(reference, args, options),
    );
    return {
      ...ctx,
      db: this.capture,
      runQuery: queryCall(async (reference, args, options) => {
        if (applicationName(reference) !== undefined) this.#stream?.word();
        return await queries(reference, args, options);
      }),
      runMutation: mutationCall(async (reference, args) => {
        const path = componentPath(reference);
        return path === undefined
          ? await this.#nested(reference, args)
          : await this.revisions.call(path, reference, args);
      }),
      scheduler: {
        runAfter: (delay, reference, ...args) =>
          this.schedules.noted(ctx.scheduler.runAfter(delay, reference, ...args)),
        runAt: (at, reference, ...args) =>
          this.schedules.noted(ctx.scheduler.runAt(at, reference, ...args)),
        cancel: (id) => ctx.scheduler.cancel(id),
      },
      storage: {
        generateUploadUrl: () => this.uploads.noted(ctx.storage.generateUploadUrl()),
        getUrl: (id: GenericId<"_storage">) => ctx.storage.getUrl(id),
        getMetadata: (id: GenericId<"_storage">) => ctx.storage.getMetadata(id),
        // A file deleted through a replicated mutation forgets the upload it was bound to; a
        // delete anywhere else is invisible to the component and leaves it (`docs/laws/files.md`,
        // Upload).
        delete: async (id: GenericId<"_storage">) => {
          await ctx.storage.delete(id);
          await ctx.runMutation(installation.component.protocol.forget, { storageId: id });
        },
      },
    };
  }

  /**
   * A nested call of an application mutation, which the manifest places as replicated: Convex runs
   * it as a subtransaction, joined to this run, on a generator this run's next draw seeds, as the
   * device runs it.
   */
  async #nested(reference: MutationRef, args: Record<string, unknown>): Promise<unknown> {
    const entropy = applicationName(reference) === undefined ? undefined : this.#stream?.word();
    assertReplicated(this.installation.manifest, reference, "mutation");
    this.#join ??= await this.ctx.runMutation(this.installation.component.protocol.join, {});
    const joined = makeFunctionReference<"mutation", Record<string, unknown>, Joined>(
      getFunctionName(reference),
    );
    try {
      const { embeddedJoined, value, refused } = await this.ctx.runMutation(joined, {
        ...args,
        [JOIN_FIELD]: {
          id: this.#join,
          ...(this.replayed === undefined ? {} : { replay: this.replayed.replay }),
          ...(entropy === undefined ? {} : { entropy }),
          ledger: this.ledger,
        },
      });
      this.#take(embeddedJoined);
      if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
      return value;
    } finally {
      this.capture.clearMaterialized();
    }
  }

  /** Refuses a join its caller's transaction does not hold. */
  static async admit(this: void, ctx: Ctx, installation: Installation, join: Join): Promise<void> {
    if (await ctx.runQuery(installation.component.protocol.joined, { id: join.id })) return;
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      `${JOIN_FIELD} is reserved for a replicated mutation's nested call.`,
    );
  }
}
