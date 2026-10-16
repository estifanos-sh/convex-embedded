import { Value } from "./value";
import { Failure } from "./failure";
import {
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnsupportedError,
  MutationRejectedError,
  storageError,
} from "../lib/error";
import type { GenericDataModel, UserIdentity } from "convex/server";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { encodePush } from "../storage/push";
import { record, text } from "../lib/record";
import { getTimerTime } from "../lib/time";
import type { CommitOptions, ScheduledFunctionKind } from "../storage/types";
import { mapped, type Writer } from "./database";
import { lineage, owner } from "./doc";
import { revisionAddress } from "../lib/hash";
import { Pointer } from "../lib/pointer";
import type { Core } from "./core";
import type { NestedOptions, Queries } from "./execute";
import { Change } from "./change";
import { FileWriter, STORAGE_TABLES } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { afterImages, ReadSet } from "./push-envelope";
import { embeddedComponentReference, Registry, type RuntimeScope } from "./registry";
import { Scheduler } from "./scheduler";
import { Metadata } from "./metadata";
import { RunRequest } from "./request";
import { functionName } from "./service";
import { Transaction } from "./transaction";
import type { Live } from "./trace";
import type { Watch } from "./watch";

interface RevisionReplay {
  createdAt: number;
  mutationId: string;
  nextCheckpointOrdinal: number;
  checkpoints: Array<{
    ordinal: number;
    operation: "create" | "retain" | "restore";
    rowId: string;
    table: string;
    revId?: string;
    revision?: Record<string, unknown>;
    /** Where `revision` names a local id, which the push maps to its hosted one. */
    idPaths?: string[];
  }>;
}

/** One row as a revision holds it: its value, or its absence. */
interface RevisionRestore {
  table: string;
  rowId: string;
  deleted: boolean;
  value?: Record<string, unknown>;
}

interface RunMutationPushCall {
  fn: string;
  rngSeed: string;
}

export interface RunMutationOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  mutationId?: string;
  /**
   * The worker that may replay this call under its id. Its answer is kept as that worker's
   * receipt, which a replay answers with instead of running the handler again.
   */
  receipt?: string;
  onAccepted?(this: void, mutationId: string): void;
  /** The client span this mutation runs under, when one is open. */
  parent?: string;
  pushCall?: RunMutationPushCall;
  /** The scheduled job this run is: its commit completes the job, so it runs at most once. */
  job?: string;
  /** The request the run serves, which every function it calls shares. */
  request?: RunRequest;
}

interface MutationRun extends RunMutationOptions {
  scope?: RuntimeScope;
  tx?: Transaction;
  argsChecked?: boolean;
  revisionReplay?: RevisionReplay;
}

interface MutationDeps {
  query: Queries;
  watch: Pick<Watch, "invalidate" | "observed">;
  kind(
    this: void,
    ref: FunctionReference,
    caller: "replicated" | "local",
  ): Promise<ScheduledFunctionKind>;
  wake: { scheduler(this: void, delayMs: number): void; remote(this: void): void };
}

/** A run's hold on the store's gate, which its commit releases when it commits. */
interface Held {
  released: boolean;
}

/** Runs mutations: each one in its own transaction, nested ones inside the parent's. */
export class Mutations {
  constructor(
    private readonly core: Core,
    private readonly deps: MutationDeps,
  ) {}

  run(ref: FunctionReference, args: Record<string, unknown>, options: MutationRun = {}) {
    return options.tx
      ? this.execute(ref, args, options)
      : this.core.trace.span(
          "runner.mutation",
          { mutation: functionName(ref) },
          (live) => this.held((gate) => this.execute(ref, args, options, live, gate)),
          options.parent,
        );
  }

  /**
   * Runs `work` behind the store's gate, so the replication client's store jobs land before or
   * after it, never between its reads. A gate that cannot come down belongs to a store that has
   * ended, which answers every later call itself.
   */
  private async held<T>(work: (gate: Held) => Promise<T>): Promise<T> {
    const { gate } = this.core.store;
    await gate.write();
    const held: Held = { released: false };
    try {
      return await work(held);
    } finally {
      if (!held.released) await gate.delete().catch(() => undefined);
    }
  }

  private async execute(
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: MutationRun,
    live?: Live,
    gate?: Held,
  ): Promise<unknown> {
    const { core, deps } = this;
    const { store } = core;
    const { query, watch, wake } = deps;
    const { scope = core.scope, tx, argsChecked = false } = options;
    // A phase's time is an attribute of the run's span, measured only while something records it.
    const timed = core.trace.observed ? live : undefined;
    let phaseAt = getTimerTime();
    const phase = (name: string): void => {
      if (timed === undefined) return;
      const now = getTimerTime();
      timed.set({ [name]: now - phaseAt });
      phaseAt = now;
    };
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "mutation", options);
    if (fn.placement === "remote") {
      throw new EmbeddedUnsupportedError(
        `${Registry.describe(ref)} is remote-only and cannot execute in the local runtime.`,
      );
    }
    // A device-placement mutation never pushes, whatever its caller sent; like any call, it keeps
    // a receipt only for a worker that may replay it.
    const device = fn.placement === "local";
    const pushCall = device ? undefined : options.pushCall;
    const reads = !tx && pushCall ? new ReadSet() : undefined;
    const root =
      tx ??
      new Transaction(core, {
        placement: fn.placement === "local" ? "local" : "replicated",
        tracker: reads,
      });
    const mark = tx?.mark();
    const replay = options.revisionReplay;
    const replayMark = replay && {
      checkpointCount: replay.checkpoints.length,
      nextCheckpointOrdinal: replay.nextCheckpointOrdinal,
    };
    const db = root.writer(resolved.scope);
    const nested = { ...options, scope: core.scope, tx: root, allowInternal: true };
    // The component's revision functions run in-process over the local store; each that a replay
    // carries is named by its checkpoint ordinal, so the deployment's run holds it under one id.
    const revision =
      resolved.scope.instancePath === "embedded" && resolved.name.startsWith("rev:")
        ? resolved.name.slice(4)
        : undefined;
    let checked = await fn.resolve(store, args, {
      checked: argsChecked,
      pending: tx !== undefined,
    });
    if (revision === "create" || revision === "retain") {
      const expected = revisionRestore(checked);
      if (revision === "create") {
        const current = await revisionCurrent(root.writer(core.scope), checked);
        if (
          current.deleted !== expected.deleted ||
          (!expected.deleted && !Value.equal(current.value, expected.value))
        ) {
          throw new EmbeddedInvalidArgumentError(
            "rev.create must match the document visible in the current transaction.",
          );
        }
      }
      const revId = await revisionAddressed(core, expected);
      checked = { ...checked, revId };
      if (replay) {
        const ordinal = replay.nextCheckpointOrdinal;
        replay.checkpoints.push({
          ordinal,
          operation: revision,
          rowId: String(checked.rowId),
          table: String(checked.table),
          revId,
        });
        replay.nextCheckpointOrdinal += 1;
        checked = {
          ...checked,
          replay: { createdAt: replay.createdAt, mutationId: replay.mutationId, ordinal },
        };
      }
    } else if (revision === "restore") {
      // Every restore keeps the row it overwrites when the two differ, a refused write's included,
      // so a restore is undone by restoring that copy. A replay names that decision as a retain
      // checkpoint, with the copy's address or none, before the refused revision it may carry.
      const displaced = await revisionCurrent(root.writer(core.scope), checked);
      const held = record(await query.run(embeddedComponentReference("rev/get"), checked, nested));
      const target = revisionRestore(held ?? {});
      if (
        target.table !== "" &&
        (target.deleted !== displaced.deleted || !Value.equal(target.value, displaced.value))
      ) {
        await this.run(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          { ...nested, argsChecked: false },
        );
      } else if (replay) {
        replay.checkpoints.push({
          ordinal: replay.nextCheckpointOrdinal,
          operation: "retain",
          rowId: displaced.rowId,
          table: displaced.table,
        });
        replay.nextCheckpointOrdinal += 1;
      }
    }
    phase("prepare_ms");
    // A recorded mutation carries its encoded arguments from here to its terminal commit.
    const recorded =
      !tx && options.mutationId !== undefined && options.receipt !== undefined
        ? { mutationId: options.mutationId, args: Value.check(checked), owner: options.receipt }
        : undefined;
    phase("args_encode_ms");
    if (recorded !== undefined) {
      const existing = await store.mutation.write(
        { args: recorded.args, mutationId: recorded.mutationId, name: resolved.name },
        recorded.owner,
      );
      phase("begin_ms");
      options.onAccepted?.(recorded.mutationId);
      if (existing.status === "committed") {
        return existing.result ?? null;
      }
      if (existing.status === "failed") {
        throw Failure.decode(existing.error ?? `mutation failed: ${options.mutationId}`);
      }
      if (existing.status === "rejected") {
        throw new MutationRejectedError(recorded.mutationId, existing.error, existing.data);
      }
    } else if (!tx && options.mutationId !== undefined) {
      options.onAccepted?.(options.mutationId);
    }
    phaseAt = getTimerTime();
    let validated: unknown;
    const { effects } = root;
    let schedulerService: Scheduler | undefined;
    let storageService: FileWriter | undefined;
    const pushEnvelopeTimeHlc = pushCall ? store.clock.read() : undefined;
    const revisionReplay =
      replay ??
      (pushEnvelopeTimeHlc !== undefined && options.mutationId
        ? {
            createdAt: pushEnvelopeTimeHlc,
            mutationId: options.mutationId,
            nextCheckpointOrdinal: 0,
            checkpoints: [],
          }
        : undefined);
    try {
      const request =
        options.request ??
        new RunRequest(options.job ?? null, options.auth ? store.remote.token.read() : null);
      const metadata = new Metadata(
        store.deployment,
        resolved.name,
        resolved.scope.instancePath,
        "mutation",
        fn.visibility,
      );
      const child = {
        ...options,
        request,
        scope: resolved.scope,
        allowInternal: true,
        callerPlacement: fn.placement,
      };
      const runQuery = (
        childRef: FunctionReference,
        childArgs: Record<string, unknown> = {},
        nested: NestedOptions = {},
      ) => {
        if (nested.useStaleSnapshot !== true)
          return root.meter.within(nested.transactionLimits, () =>
            query.run(childRef, childArgs, { ...child, tx: root }),
          );
        // A stale snapshot is the store as the mutation found it: one store state, without the
        // writes the mutation staged, and nothing it reads charged to the mutation.
        const meter = root.meter.stale();
        return meter.within(nested.transactionLimits, () =>
          query.run(childRef, childArgs, {
            ...child,
            tx: undefined,
            meter,
            snapshot: root.snapshot,
          }),
        );
      };
      const scheduler = (): Scheduler =>
        (schedulerService ??= new Scheduler(
          core,
          { kind: (ref) => deps.kind(ref, device ? "local" : "replicated") },
          {
            local: device,
            wake: wake.scheduler,
            effects,
            meter: root.meter,
          },
        ));
      const runHandler = () =>
        fn.handler(
          {
            auth: { getUserIdentity: async () => options.auth ?? null },
            db,
            meta: {
              getFunctionMetadata: async () => metadata.function(),
              getTransactionMetrics: async () => root.meter.metrics(),
              getDeploymentMetadata: () => metadata.deployment(),
              getRequestMetadata: async () => request.metadata,
              getSnapshotTs: () => root.snapshot.read(),
            },
            runQuery,
            runMutation: (
              childRef: FunctionReference,
              childArgs: Record<string, unknown> = {},
              nested: NestedOptions = {},
            ) =>
              fn.placement === "replicated" && Registry.path(childRef) === null
                ? Promise.reject(
                    new EmbeddedUnsupportedError(
                      "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
                    ),
                  )
                : root.meter.within(nested.transactionLimits, () =>
                    this.run(childRef, childArgs, {
                      ...child,
                      tx: root,
                      argsChecked: false,
                      revisionReplay,
                    }),
                  ),
            get scheduler(): Scheduler {
              return scheduler();
            },
            get storage(): FileWriter {
              if (fn.placement === "local") {
                throw new EmbeddedUnsupportedError("Local functions cannot access file storage.");
              }
              return (storageService ??= new FileWriter(core, effects));
            },
          },
          checked,
        );
      const result = await (!tx && pushCall && pushEnvelopeTimeHlc !== undefined
        ? core.entropy(pushEnvelopeTimeHlc, pushCall.rngSeed, runHandler)
        : runHandler());
      validated = fn.result(result, true);
      if (!tx) await root.settle();
      if (revision === "restore" && refused(record(validated))) {
        // A refused write the deployment may never have held: its replay carries the revision,
        // its ids the ones this replica maps to, and the handler writes its values again.
        const local = await localRevision(core, record(validated) ?? {});
        validated = local;
        if (replay) {
          replay.checkpoints.push({
            ordinal: replay.nextCheckpointOrdinal,
            operation: "restore",
            rowId: String(checked.rowId),
            table: String(checked.table),
            revision: local,
            idPaths: localIdPaths(core.scope, local),
          });
          replay.nextCheckpointOrdinal += 1;
        }
      }
      phase("handler_ms");
    } catch (error) {
      if (mark !== undefined) root.rewind(mark);
      if (recorded !== undefined) {
        await store.mutation
          .fail(recorded.mutationId, Failure.encode(error))
          .catch(() => undefined);
      }
      throw error;
    }
    if (tx) return validated;
    try {
      const watching = watch.observed;
      const batchInfo = root.batch(watching);
      const resultHasCommitTs = Value.pending(validated);
      const batchHasCommitTs = batchInfo.batch.pendingCommitTs === true;
      const afterImagesHaveCommitTs =
        batchHasCommitTs &&
        batchInfo.rootBatch.docWrites.some((write) => write.pendingCommitTs === true);
      const requiresCommitTs = resultHasCommitTs || batchHasCommitTs;
      phase("batch_ms");
      const recordedResult =
        recorded === undefined ? undefined : { ...recorded, result: Value.check(validated) };
      phase("result_encode_ms");
      let pushRecord: Uint8Array | undefined;
      let pushEnvelopeNowMs: number | undefined;
      if (pushCall !== undefined && reads !== undefined) {
        const mutationId = options.mutationId;
        if (mutationId === undefined) {
          throw new EmbeddedInvariantError("A remote push requires the local mutation ID.");
        }
        // The origin log keys the envelope by whole milliseconds; the clock reads a fractional HLC.
        pushEnvelopeNowMs = Math.floor(pushEnvelopeTimeHlc ?? store.clock.read());
        pushRecord = encodePush({
          mutationId,
          replayId: "",
          logicalFingerprint: "",
          commitSeq: 0,
          runtime: {
            schemaHash: core.schema.hash ?? "local",
            moduleGraphHash: core.moduleGraphHash,
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          functionName: pushCall.fn,
          args: Value.check(checked),
          idPaths: fn.idPaths(checked),
          mutationTime: pushEnvelopeNowMs,
          randomSeed: pushCall.rngSeed,
          localSchedules: effects.schedules.map((job) => job.jobId),
          inserts: (batchInfo.rootBatch.freshIds ?? []).map((fresh) => ({
            table: fresh.table,
            localId: fresh.id,
          })),
          reads: reads.rows(),
          bases: [],
          uploads: effects.uploads.length,
          afterImages: afterImages(batchInfo.rootBatch, core.scope.schema),
          revisionCheckpoints: (revisionReplay?.checkpoints ?? []).map((checkpoint) => ({
            operation: checkpoint.operation,
            table: checkpoint.table,
            rowId: checkpoint.rowId,
            ...(checkpoint.revId === undefined ? {} : { revId: checkpoint.revId }),
            ...(checkpoint.revision === undefined
              ? {}
              : { revision: Value.check(checkpoint.revision) }),
            idPaths: checkpoint.idPaths ?? [],
          })),
        });
      }
      const push =
        pushRecord === undefined || pushEnvelopeNowMs === undefined
          ? undefined
          : {
              record: pushRecord,
              nowMs: pushEnvelopeNowMs,
              ...(afterImagesHaveCommitTs ? { afterImagesCommitTs: true as const } : {}),
            };
      const commitTs = requiresCommitTs;
      const terminal =
        recordedResult === undefined
          ? undefined
          : {
              mutation: "terminal" as const,
              mutationArgs: recordedResult.args,
              mutationId: recordedResult.mutationId,
              mutationName: resolved.name,
              mutationResult: recordedResult.result,
              ...(resultHasCommitTs ? { mutationResultCommitTs: true as const } : {}),
            };
      const commitOptions: CommitOptions =
        fn.placement === "local"
          ? terminal === undefined
            ? { changes: "omit", source: "device", commitTs }
            : { changes: "omit", source: "device", commitTs, ...terminal }
          : terminal !== undefined
            ? {
                changes: "omit",
                source: "local",
                commitTs,
                ...terminal,
                ...(push === undefined ? {} : { push }),
              }
            : options.mutationId !== undefined && push !== undefined
              ? {
                  changes: "omit",
                  source: "local",
                  commitTs,
                  mutation: "push",
                  mutationId: options.mutationId,
                  push,
                }
              : { changes: "omit", source: "local", commitTs, mutation: "none" };
      if (effects.schedules.length > 0) batchInfo.batch.schedules = effects.schedules;
      if (effects.cancels.length > 0) batchInfo.batch.cancels = effects.cancels;
      if (effects.deletes.size > 0) {
        batchInfo.batch.fileDeletes = [...effects.deletes];
        batchInfo.change?.add(Change.wholesale(STORAGE_TABLES));
      }
      if (options.job !== undefined)
        batchInfo.batch.completes = { jobId: options.job, nowMs: core.now() };
      batchInfo.change?.add(Change.effects(batchInfo.batch));
      const commit = await core.trace.commit(
        {
          writes: batchInfo.batch.docWrites.length + (batchInfo.batch.idMappings?.length ?? 0),
          deletes: batchInfo.batch.deletes.length,
        },
        () =>
          store.commit(
            batchInfo.batch,
            gate === undefined ? commitOptions : { ...commitOptions, gate: true },
          ),
      );
      // The commit's own job released the gate this run held.
      if (gate !== undefined) gate.released = true;
      if (requiresCommitTs && commit.commitTs === undefined) {
        throw new EmbeddedInvariantError(
          "storage committed db.vars.commitTs without returning its allocated timestamp",
        );
      }
      const resolvedResult =
        commit.commitTs === undefined ? validated : Value.resolve(validated, commit.commitTs);
      phase("commit_ms");
      if (pushRecord !== undefined) wake.remote();
      if (batchInfo.change) watch.invalidate(batchInfo.change);
      phase("notify_ms");
      for (const notify of effects.committed) notify();
      return resolvedResult;
    } catch (error) {
      if (mark !== undefined) root.rewind(mark);
      if (replayMark && replay) {
        replay.nextCheckpointOrdinal = replayMark.nextCheckpointOrdinal;
        replay.checkpoints.length = replayMark.checkpointCount;
      }
      throw storageError(error);
    }
  }
}

/** The row a revision names as the transaction sees it now: its value, or its absence. */
async function revisionCurrent(
  db: Writer<GenericDataModel>,
  args: Record<string, unknown>,
): Promise<RevisionRestore> {
  const table = String(args.table);
  const rowId = String(args.rowId);
  const current = await db.get(rowId);
  if (current === null) return { table, rowId, deleted: true };
  const value = Object.fromEntries(Object.entries(current).filter(([key]) => !key.startsWith("_")));
  return { table, rowId, deleted: false, value };
}

// What the component's `rev` functions take and return, as their validators shape it; an empty
// table names no revision.
function revisionRestore(fields: Record<string, unknown>): RevisionRestore {
  const deleted = fields.deleted === true;
  return {
    table: text(fields.table) ?? "",
    rowId: text(fields.rowId) ?? "",
    deleted,
    ...(!deleted && { value: Value.plain(fields.value) }),
  };
}

/** The revision's content address, its row and each id in its values named by lineage id. */
async function revisionAddressed(core: Core, row: RevisionRestore): Promise<string> {
  const walk = core.scope.schema.get(row.table)?.walk;
  let value: unknown = row.value === undefined ? undefined : structuredClone(row.value);
  if (value !== undefined && walk !== undefined)
    for (const { path, tables, id } of walk.references(value)) {
      const table = owner(id);
      if (table !== undefined && tables.includes(table))
        value = Pointer.write(value, path, await lineage(core.store, table, id));
    }
  return revisionAddress({
    table: row.table,
    lineage: await lineage(core.store, row.table, row.rowId),
    deleted: row.deleted,
    value,
  });
}

function refused(revision: Record<string, unknown> | undefined): boolean {
  return revision?.origin === "rejected";
}

/** The revision with each id its table's validator types mapped to this replica's local one. */
async function localRevision(
  core: Core,
  revision: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  const value = record(revision.value);
  const walk = core.scope.schema.get(String(revision.table))?.walk;
  if (value === undefined || walk === undefined) return revision;
  let local: unknown = value;
  for (const { path, tables, id } of walk.references(value)) {
    if (owner(id) !== undefined) continue;
    const found = await mapped(core.store, tables, id);
    if (found !== undefined) local = Pointer.write(local, path, found);
  }
  return { ...revision, value: local };
}

function localIdPaths(scope: RuntimeScope, revision: Record<string, unknown>): string[] {
  const walk = scope.schema.get(String(revision.table))?.walk;
  if (walk === undefined) return [];
  return walk
    .references(revision.value)
    .filter(({ id }) => owner(id) !== undefined)
    .map(({ path }) => `/value${path}`);
}
