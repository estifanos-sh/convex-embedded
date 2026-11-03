import { Tagged } from "./tagged";
import { asObjectValidator, v } from "convex/values";
import type { GenericValidator, Infer, PropertyValidators, ValidatorJSON } from "convex/values";
import { internalMutationGeneric } from "convex/server";
import type {
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { Meter } from "../component/meter";
import type { Based } from "../component/sequenced/answers";
import { currentRuntime } from "../contract/wire";
import { EmbeddedDefinitionError, errorMessage, hostedError } from "../lib/error";
import { type HostedIds, validateJson } from "../client/validate";
import { validatorJson } from "../schema/meta";
import { Writer } from "../sequence/id";
import { decodeRecord } from "../sequence/op";
import { Detach } from "./detach";
import { Identities } from "./identities";
import {
  Envelopes,
  type Forward,
  type Forwarded,
  forwardedValidator,
  type Join,
  type Joined,
  joinedValidator,
  mutationTransportValidator,
  type Replayed,
  replayedValidator,
  type Replay,
} from "./batch";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { Inserts } from "./inserts";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Transport } from "./transport";
import { Writes, type Written } from "./writes";
import type { Replace } from "../../../../docs/spec/search/versions.yaml";
import type { Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Window } from "../../../../docs/spec/fields/base.yaml";
import type { Forward as ForwardLaw } from "../../../../docs/spec/sync/push.yaml";
import type { Admitted } from "../../../../docs/spec/mutations/replay.yaml";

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
type MutationTransport = Infer<typeof mutationTransportValidator>;

/**
 * Registers one replicated mutation: the application's function, a hosted run with exactly the
 * arguments and return value it declared, and beside it, for the generated module to export
 * (`Transport`), the internal mutation that runs the same handler for a device's record or a
 * nested call inside another replicated mutation's run.
 */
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
  if (Object.hasOwn(args.fields, Transport.FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded mutation argument ${Transport.FIELD} is reserved.`);
  }
  const returns =
    definition.returns === undefined ? undefined : asObjectValidator(definition.returns);
  const run = new Mutation(installation, handler, returns && validatorJson(returns));
  const registered = base({
    args,
    ...(returns === undefined ? {} : { returns }),
    handler: (ctx: Ctx, authored: Record<string, unknown>) =>
      run.hosted(Meter.guard(ctx), authored),
  });
  const replayable = "isPublic" in registered && registered.isPublic === true;
  const transport = internalMutationGeneric({
    args: args.extend({ [Transport.FIELD]: mutationTransportValidator }),
    returns: v.union(replayedValidator, joinedValidator, forwardedValidator),
    handler: async (
      ctx: Ctx,
      {
        [Transport.FIELD]: transport,
        ...authored
      }: Record<string, unknown> & { [Transport.FIELD]: MutationTransport },
    ): Promise<Replayed | Joined | Forwarded> => {
      const guarded = Transport.ctx(Meter.guard(ctx), replayable ? "public" : "internal");
      if ("join" in transport) return await run.joined(guarded, authored, transport.join);
      const { name } = await guarded.meta.getFunctionMetadata();
      // A device calls only public functions, so its record names no internal one.
      if (!replayable)
        throw hostedError(
          "EMBEDDED_UNSUPPORTED",
          `Embedded mutation replication cannot invoke internal mutation ${name}.`,
        );
      if ("forward" in transport) return await run.forwarded(guarded, authored, transport.forward);
      return await run.replay(guarded, name, authored, transport.replay);
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: transport,
  });
}

/**
 * One replicated mutation's runs on the deployment ({@link Write}): a hosted
 * run (internal, scheduled, cron, or a call no device made) places its collaborative writes at
 * each field's head under the field's hosted writer, and the run of a device's record compiles them
 * against the `B` each field's read stood on, model A deciding merge, Head or none. Plain fields
 * are plain Convex: the run writes them as it goes, and a run that throws writes nothing. A run of
 * it nested in another replicated mutation's joins that run (`Run`), whose record its writes join.
 */
export class Mutation {
  constructor(
    private readonly installation: Installation,
    private readonly handler: MutationHandler,
    private readonly returns: ValidatorJSON | undefined,
  ) {}

  /** A run no device made: its collaborative writes placed under each field's hosted writer. */
  async hosted(ctx: Ctx, authored: Record<string, unknown>): Promise<unknown> {
    return (await this.#hosted(ctx, authored)).result;
  }

  /** {@link ForwardLaw} */
  async forwarded(
    ctx: Ctx,
    authored: Record<string, unknown>,
    { replicaId, replicaRoot, shown }: Forward,
  ): Promise<Forwarded> {
    const { result, capture, writes } = await this.#hosted(ctx, authored);
    const value = result === undefined ? null : result;
    const refused = this.#refusal(value, capture);
    if (refused !== undefined) throw hostedError("EMBEDDED_INVALID_ARGUMENT", refused);
    const named = new Set(shown);
    const held = writes.filter(({ ref }) => named.has(ref));
    if (held.length === 0) return { value, shown: [] };
    const identity = await Identities.of(ctx);
    const placed = await ctx.runQuery(this.installation.component.protocol.shown, {
      ...(identity === undefined ? {} : { identity }),
      replicaId,
      replicaRoot,
      fields: held.map(({ ref }) => ref),
    });
    const values = new Map(held.map(({ ref, written }) => [ref, written]));
    return {
      value,
      shown: placed.map(({ field, seq }) => ({ field, seq, value: values.get(field) ?? null })),
    };
  }

  async #hosted(
    ctx: Ctx,
    authored: Record<string, unknown>,
  ): Promise<{ result: unknown; capture: Capture; writes: readonly Written[] }> {
    const { component } = this.installation;
    const run = new Run(ctx, this.installation, undefined);
    try {
      const result = await run.handle(this.handler, authored);
      await run.drain();
      const writes = await new Writes(run.capture, run.source, this.installation).list();
      await run.close();
      if (writes.length > 0)
        await ctx.runMutation(component.sequencer.write, {
          writes: this.#queued(writes),
          ...(await this.installation.search.handed()),
        });
      await this.#version(ctx, run.capture);
      await new Detach(ctx, this.installation).rows(await run.capture.deleted());
      return { result, capture: run.capture, writes };
    } catch (error) {
      // A run past a Convex limit is refused typed, naming the limit, as a device's is.
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /**
   * A nested call of this mutation by another replicated mutation's run, which it joins: its
   * handler's writes are the caller's, so it hands them to the join, answers how far the join
   * counted, and the caller's run compiles and settles them.
   */
  async joined(ctx: Ctx, authored: Record<string, unknown>, join: Join): Promise<Joined> {
    const run = new Run(
      ctx,
      this.installation,
      undefined,
      await Run.admit(ctx, this.installation, join),
    );
    const handled = await run.handle(this.handler, authored);
    const value = handled === undefined ? null : handled;
    // Convex checks a nested call's return value after its subtransaction commits, so a value its
    // validator refuses keeps the call's writes: the join keeps them, and the refusal goes back.
    const refused = this.#refusal(value, run.capture);
    const embeddedJoined = await run.answer();
    return { embeddedJoined, value, ...(refused === undefined ? {} : { refused }) };
  }

  #refusal(value: unknown, ids: HostedIds): string | undefined {
    if (this.returns === undefined) return undefined;
    try {
      validateJson(value, this.returns, "return value", ids);
      return undefined;
    } catch (error) {
      return errorMessage(error);
    }
  }

  /**
   * The run of a device's record: the handler runs on the data the records before it left, its
   * collaborative reads answered by `B`, its writes compiled against it, and the record settles
   * with what the run did, its nested calls' writes included, where its admission is read
   * ({@link Admitted}). A handler that throws, or a settle that does not admit the record, writes
   * nothing here, and the batch answers the record through `refuse`.
   */
  async replay(
    ctx: Ctx,
    functionName: string,
    authored: Record<string, unknown>,
    replay: Replay,
  ): Promise<Replayed> {
    const { component } = this.installation;
    const { pushed } = replay;
    const runtime = currentRuntime({ contractId: replay.contractId });
    const writer = Writer.replica(replay.replicaId).bytes.slice().buffer;
    const record = decodeRecord(new Uint8Array(pushed.record));
    const identity = await Identities.of(ctx);
    const files =
      pushed.files.length === 0
        ? []
        : await ctx.runQuery(component.protocol.carried, {
            ...(identity === undefined ? {} : { identity }),
            replicaId: replay.replicaId,
            storageIds: pushed.files.map(({ storageId }) => storageId),
          });
    const run = new Run(ctx, this.installation, { replay, record, files });
    await Tagged.run(pushed.randomSeed, async () => {
      await run.handle(this.handler, authored);
      await run.drain();
    });
    run.schedules.finish();
    run.uploads.finish();
    run.revisions.finish(pushed.revisionCheckpoints.length);
    const capture = run.capture;
    const inserts = Inserts.match(pushed.inserts, capture.ledger.inserts());
    for (const { table, id, localId } of inserts.taken)
      if (localId !== undefined) capture.lineages.inserted(table, id, localId);
    const writes = await new Writes(capture, run.source, this.installation).list(
      inserts.lineages,
      true,
    );
    await run.close();
    const settled = {
      writer,
      ...(identity === undefined ? {} : { identity }),
      record: pushed.record,
      root: replay.replicaRoot,
      push: Envelopes.of(
        replay.deployment,
        replay.replicaId,
        runtime.contractId,
        { ...pushed, args: authored, functionName },
        record.counter,
      ),
      acked: replay.acked,
      effects: {
        inserts: inserts.taken.map(({ ordinal, table, id }) => ({ ordinal, table, id })),
        schedules: run.schedules.list().map((id, ordinal) => ({ ordinal, id })),
        uploads: run.uploads.list().map((url, ordinal) => ({ ordinal, url })),
        revisions: run.revisions.named(),
      },
      inserted: inserts.taken.flatMap(({ ordinal, table, id, localId }) =>
        localId === undefined ? [] : [{ table, id, ordinal, lineage: localId }],
      ),
      stood: replay.stood,
      epoch: replay.epoch,
    };
    const answered =
      writes.length === 0
        ? await ctx.runMutation(component.receipts.settle, settled)
        : await ctx.runMutation(component.sequencer.enqueue, {
            ...settled,
            // A record's `B` may fold every record of its writer from its `since` on, a resolved
            // one included, so no row from there is released while it may be resent.
            released: Math.min(...replay.pending, record.since),
            wake: replay.wake,
            writes: this.#queued(writes, true),
            ...(await this.installation.search.handed()),
          });
    await this.#version(ctx, capture);
    await new Detach(ctx, this.installation).rows(await capture.deleted());
    // The answer discloses only the rows this run of the handler wrote: a row the device's run
    // wrote and this one left as it was is answered by nothing, and its device settles it onto the
    // row its pages hold.
    return { ...answered, rows: await capture.changes() };
  }

  /**
   * Each written field as the component queues it; a field it starts that a search index names
   * with where its sequencer writes the text's copy.
   */
  #queued(writes: readonly Written[], windowed = false) {
    const queued = [];
    for (const written of writes) {
      const { table, rowId, field, ref, lineage, kind, base, windows, unnamed } = written;
      const search = this.installation.search.of(written);
      queued.push({
        field: ref,
        ...(kind === undefined ? {} : { kind }),
        place: { table, rowId, field },
        lineage,
        ...(base === undefined ? {} : { base: windowed ? Mutation.#sealed(base) : base }),
        written: written.written,
        ...(windows === undefined ? {} : { windows: [...windows] }),
        ...(unnamed === undefined ? {} : { unnamed: [...unnamed] }),
        ...(search === undefined ? {} : { search }),
      });
    }
    return queued;
  }

  /** {@link Window} */
  static #sealed(this: void, base: Based): Based {
    const { value: _value, json: _json, ...sealed } = base;
    return sealed;
  }

  /**
   * A version of the searched texts of each row the run changed search filters of
   * ({@link Replace}): one the transaction's placement of the text already wrote is
   * rewritten with the filters the run left.
   */
  async #version(ctx: Ctx, capture: Capture): Promise<void> {
    const { component, searched } = this.installation;
    const rows = [];
    for (const { table, rowId } of await capture.filtered()) {
      const fields = [...(searched.get(table) ?? [])];
      if (fields.length > 0) rows.push({ table, rowId, fields });
    }
    if (rows.length > 0)
      await ctx.runMutation(component.sequencer.version, {
        rows,
        ...(await this.installation.search.handed()),
      });
  }
}
