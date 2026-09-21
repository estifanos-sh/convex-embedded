import type { GenericDataModel, UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { record, shaped, text } from "../lib/record";
import { getTimerTime } from "../lib/time";
import type {
  CommitOptions,
  MergeRevisionSnapshot,
  ScheduledFunctionKind,
  ScheduledJob,
  TableDef,
} from "../storage/types";
import { decode, decodeError, encode, encodeError, equals, jsonValue, plain } from "./codec";
import { namespaceStore } from "./components";
import type { Writer } from "./database";
import { commitSpan, type Core } from "./core";
import { authService, type Queries } from "./execute";
import { FileWriter, type StorageWriterService } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { hasPendingCommitTs, pendingCommitTsRead } from "./pending";
import { afterImages, ReadSet, readWitness, resultHash } from "./push-envelope";
import {
  describeRef,
  embeddedComponentReference,
  ensureSamePlacement,
  ensureVisible,
  extractReferencePath,
  idPathsForArgs,
  kindMismatch,
  resolveBatchCommitTs,
  resolveFunctionAddress,
  resolveMutationArgs,
  validateReturn,
  type RuntimeScope,
} from "./registry";
import { Scheduler, type SchedulerService } from "./scheduler";
import { functionName } from "./service";
import { Transaction, type RevisionRestoreExpectation } from "./transaction";
import type { Live } from "./trace";
import type { Watch } from "./watch";

type Rows = Writer<GenericDataModel>["rows"];

interface RevisionReplay {
  createdAt: number;
  mutationId: string;
  nextCheckpointOrdinal: number;
  nextOrdinal: number;
  checkpoints: Array<{
    ordinal: number;
    operation: "create" | "retain";
    rowId: string;
    table: string;
    snapshots: MergeRevisionSnapshot[];
  }>;
}

export interface RunMutationPushCall {
  fn: string;
  rngSeed: string;
}

export interface RunMutationOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  mutationIsFresh?: boolean;
  mutationId?: string;
  onAccepted?(this: void, mutationId: string): void;
  /** The client span this mutation runs under, when one is open. */
  parent?: string;
  pushCall?: RunMutationPushCall;
  revisionReplay?: RevisionReplay;
}

export interface MutationRun extends RunMutationOptions {
  scope?: RuntimeScope;
  tx?: Transaction;
  argsChecked?: boolean;
}

export interface MutationDeps {
  query: Queries;
  watch: Pick<Watch, "invalidate" | "observed">;
  kind(this: void, ref: FunctionReference): Promise<ScheduledFunctionKind>;
  wake: { scheduler(this: void, delayMs: number): void; remote(this: void): void };
}

/** Runs mutations: each one in its own transaction, nested ones inside the parent's. */
export class Mutations {
  private readonly tables: Map<string, TableDef>;

  constructor(
    private readonly core: Core,
    private readonly deps: MutationDeps,
  ) {
    this.tables = new Map(core.schema.tables.map((table) => [table.name, table]));
  }

  run(ref: FunctionReference, args: Record<string, unknown>, options: MutationRun = {}) {
    return options.tx
      ? this.execute(ref, args, options)
      : this.core.trace.span(
          "runner.mutation",
          { mutation: functionName(ref) },
          (live) => this.execute(ref, args, options, live),
          options.parent,
        );
  }

  private async execute(
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: MutationRun,
    live?: Live,
  ): Promise<unknown> {
    const { core, deps, tables } = this;
    const { store } = core;
    const { query, watch, wake } = deps;
    const { scope = core.scope, tx, argsChecked = false } = options;
    let phaseAt = getTimerTime();
    const phase = (name: string): void => {
      if (live === undefined) return;
      const now = getTimerTime();
      live.set({ [name]: now - phaseAt });
      phaseAt = now;
    };
    const resolved = resolveFunctionAddress(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    if (fn.kind !== "mutation") throw kindMismatch(fn, ref, "mutation");
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    if (fn.placement === "remote") {
      throw new Error(
        `${describeRef(ref)} is remote-only and cannot execute in the local runtime.`,
      );
    }
    const reads = !tx && options.pushCall ? new ReadSet() : undefined;
    const root =
      tx ??
      new Transaction(core, {
        placement: fn.placement === "local" ? "local" : "replicated",
        tracker: reads,
        disclosure: fn.mergeDisclosure,
      });
    const snapshot = tx?.snapshot();
    const revisionReplaySnapshot = options.revisionReplay
      ? {
          checkpointCount: options.revisionReplay.checkpoints.length,
          nextCheckpointOrdinal: options.revisionReplay.nextCheckpointOrdinal,
          nextOrdinal: options.revisionReplay.nextOrdinal,
        }
      : undefined;
    const resolvedWriter = root.writer(resolved.scope);
    const componentRevision =
      resolved.scope.instancePath === "embedded" && resolved.name.startsWith("rev:")
        ? resolved.name.slice(4)
        : undefined;
    const captureRevisionSnapshots = async (
      revision: Record<string, unknown>,
    ): Promise<MergeRevisionSnapshot[]> => {
      const table = String(revision.table);
      const rowId = String(revision.rowId);
      const batch = root.batch().rootBatch;
      return await store.merge.materialize.read(table, rowId, batch.mergeOps ?? []);
    };
    if (componentRevision === "create" && options.revisionReplay) {
      await validateRevisionCreate(root.writer(core.scope).rows, args);
      const ordinal = options.revisionReplay.nextOrdinal;
      const checkpointOrdinal = options.revisionReplay.nextCheckpointOrdinal;
      const snapshots = await captureRevisionSnapshots(args);
      options.revisionReplay.checkpoints.push({
        ordinal: checkpointOrdinal,
        operation: "create",
        rowId: String(args.rowId),
        table: String(args.table),
        snapshots,
      });
      options.revisionReplay.nextCheckpointOrdinal += 1;
      const replay = {
        createdAt: options.revisionReplay.createdAt,
        mutationId: options.revisionReplay.mutationId,
        ordinal,
      };
      options.revisionReplay.nextOrdinal += 1;
      return await this.run(
        embeddedComponentReference("rev/createReplay"),
        { ...args, replay, snapshots },
        { ...options, scope: core.scope, allowInternal: true },
      );
    }
    const checked = await resolveMutationArgs(
      namespaceStore(store, resolved.scope.instancePath),
      fn,
      args,
      argsChecked,
      tx !== undefined,
    );
    if (componentRevision === "create") {
      await validateRevisionCreate(root.writer(core.scope).rows, checked);
      const snapshots = await captureRevisionSnapshots(checked);
      return await this.run(
        embeddedComponentReference("rev/createLocal"),
        { ...checked, snapshots },
        { ...options, scope: core.scope, allowInternal: true, argsChecked: false },
      );
    } else if (componentRevision === "retain") {
      const snapshots = await captureRevisionSnapshots(checked);
      if (options.revisionReplay) {
        options.revisionReplay.checkpoints.push({
          ordinal: options.revisionReplay.nextCheckpointOrdinal,
          operation: "retain",
          rowId: String(checked.rowId),
          table: String(checked.table),
          snapshots,
        });
        options.revisionReplay.nextCheckpointOrdinal += 1;
      }
      return await this.run(
        embeddedComponentReference("rev/retainLocal"),
        { ...checked, snapshots },
        { ...options, scope: core.scope, allowInternal: true, argsChecked: false },
      );
    }
    const displaced =
      componentRevision === "restore"
        ? await revisionCurrent(root.writer(core.scope).rows, checked)
        : undefined;
    if (componentRevision === "restore" && displaced !== undefined) {
      const target = revision(
        await query.run(embeddedComponentReference("rev/get"), checked, {
          ...options,
          scope: core.scope,
          tx: root,
          allowInternal: true,
        }),
      );
      if (
        target &&
        (target.deleted !== displaced.deleted || !equals(target.value, displaced.value))
      ) {
        await this.run(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          { ...options, scope: core.scope, tx: root, allowInternal: true, argsChecked: false },
        );
      }
    }
    phase("prepare_ms");
    // A recorded mutation carries its encoded arguments from here to its terminal commit.
    const recorded =
      options.mutationId !== undefined &&
      !(options.mutationIsFresh && options.pushCall !== undefined)
        ? { mutationId: options.mutationId, args: encode(checked) }
        : undefined;
    phase("args_encode_ms");
    if (!tx && recorded !== undefined && store.mutation && !options.mutationIsFresh) {
      const existing = await store.mutation.write({
        args: recorded.args,
        mutationId: recorded.mutationId,
        name: resolved.name,
      });
      phase("begin_ms");
      options.onAccepted?.(recorded.mutationId);
      if (existing.status === "committed") {
        return existing.result === undefined ? null : decode(existing.result);
      }
      if (existing.status === "failed") {
        throw decodeError(existing.error ?? `mutation failed: ${options.mutationId}`);
      }
    } else if (!tx && options.mutationId !== undefined) {
      options.onAccepted?.(options.mutationId);
    }
    phaseAt = getTimerTime();
    let validated: unknown;
    const pendingSchedules: Array<() => Promise<void>> = [];
    const pendingScheduleRows: ScheduledJob[] = [];
    const scheduledJobs: string[] = [];
    const generatedUploadUrls: string[] = [];
    let schedulerService: SchedulerService | undefined;
    let storageService: StorageWriterService | undefined;
    const pushEnvelopeTimeHlc = options.pushCall ? store.clock.read() : undefined;
    const revisionReplay =
      options.revisionReplay ??
      (pushEnvelopeTimeHlc !== undefined && options.mutationId
        ? {
            createdAt: pushEnvelopeTimeHlc,
            mutationId: options.mutationId,
            nextCheckpointOrdinal: 0,
            nextOrdinal: 0,
            checkpoints: [],
          }
        : undefined);
    try {
      const scheduler = (): SchedulerService =>
        (schedulerService ??= new Scheduler(
          core,
          {
            kind: deps.kind,
            mutation: (childRef, childArgs = {}) =>
              core.queue(() =>
                this.run(childRef, childArgs, {
                  ...options,
                  scope: resolved.scope,
                  tx: undefined,
                  argsChecked: false,
                  allowInternal: true,
                  callerPlacement: fn.placement,
                }),
              ),
            query: (childRef, childArgs = {}) =>
              query.run(childRef, childArgs, {
                ...options,
                scope: resolved.scope,
                db: resolvedWriter.db,
                tx: root,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
          },
          {
            wake: wake.scheduler,
            pending: tx ? undefined : pendingSchedules,
            scheduled: scheduledJobs,
            pendingRows: core.remoteEnabled ? undefined : pendingScheduleRows,
          },
        ));
      const runHandler = () =>
        fn.handler(
          {
            auth: authService(options.auth ?? null),
            db: resolvedWriter.db,
            meta: {},
            runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              query.run(childRef, childArgs, {
                ...options,
                scope: resolved.scope,
                db: resolvedWriter.db,
                tx: root,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            runSnapshotQuery: (
              childRef: FunctionReference,
              childArgs: Record<string, unknown> = {},
            ) =>
              query.run(childRef, childArgs, {
                ...options,
                scope: resolved.scope,
                tx: root,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              fn.placement === "replicated" && extractReferencePath(childRef) === null
                ? Promise.reject(
                    new Error(
                      "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
                    ),
                  )
                : this.run(childRef, childArgs, {
                    ...options,
                    scope: resolved.scope,
                    tx: root,
                    argsChecked: false,
                    allowInternal: true,
                    callerPlacement: fn.placement,
                    revisionReplay,
                  }),
            get scheduler(): SchedulerService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot schedule functions.");
              }
              return scheduler();
            },
            get storage(): StorageWriterService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot access file storage.");
              }
              return (storageService ??= new FileWriter(core, {
                store: namespaceStore(store, resolved.scope.instancePath),
                generated: generatedUploadUrls,
              }));
            },
          },
          checked,
        );
      const result = await (!tx && options.pushCall && pushEnvelopeTimeHlc !== undefined
        ? core.entropy(pushEnvelopeTimeHlc, options.pushCall.rngSeed, runHandler)
        : runHandler());
      validated = validateReturn(fn, result, true);
      if (componentRevision === "restore") {
        const restored = revision(validated);
        if (restored === undefined) throw new Error("rev.restore must return the revision.");
        const snapshots = revisionSnapshots(
          await query.run(embeddedComponentReference("rev/restoreRead"), checked, {
            ...options,
            scope: core.scope,
            tx: root,
            allowInternal: true,
          }),
        );
        const restoredFields = new Set(snapshots.map((snapshot) => snapshot.field));
        for (const snapshot of snapshots) {
          root.writer(core.scope).mergeRestore({
            table: restored.table,
            id: restored.rowId,
            ...snapshot,
          });
        }
        for (const field of tables.get(restored.table)?.mergeFields ?? []) {
          if (restoredFields.has(field.field)) continue;
          root.writer(core.scope).mergeRestore({
            table: restored.table,
            id: restored.rowId,
            field: field.field,
            kind: field.kind,
            clear: true,
          });
        }
        root.writer(core.scope).revisionRestore(restored);
        root.revisionRestore(restored);
      }
      phase("handler_ms");
    } catch (error) {
      if (snapshot) root.restore(snapshot);
      if (!tx && recorded !== undefined && store.mutation) {
        if (options.mutationIsFresh) {
          await store.mutation
            .write(
              {
                args: recorded.args,
                mutationId: recorded.mutationId,
                name: resolved.name,
              },
              { fresh: true },
            )
            .catch(() => undefined);
        }
        await store.mutation.fail(recorded.mutationId, encodeError(error)).catch(() => undefined);
      }
      throw error;
    }
    if (tx) return validated;
    try {
      await root.validateRevisionRestores();
      const watching = watch.observed;
      const localSchedules = !core.remoteEnabled && pendingScheduleRows.length > 0;
      const canCommitOneDocWrite =
        !watching &&
        !core.trace.observed &&
        !!store.commitOneDocWrite &&
        !options.pushCall &&
        !localSchedules &&
        !hasPendingCommitTs(validated);
      const oneDocWrite = canCommitOneDocWrite ? root.oneDocWrite() : undefined;
      const batchInfo = oneDocWrite ? undefined : root.batch(watching);
      // Everything a one-document commit skips reads the batch through here, so a path that
      // reaches the batch on the fast path fails loudly instead of dereferencing nothing.
      const batched = () => {
        if (batchInfo === undefined) throw new Error("a one-document commit has no batch");
        return batchInfo;
      };
      const resultHasCommitTs = hasPendingCommitTs(validated);
      const batchHasCommitTs = batchInfo?.batch.pendingCommitTs === true;
      const afterImagesHaveCommitTs =
        batchHasCommitTs &&
        batched().rootBatch.docWrites.some((write) => write.pendingCommitTs === true);
      const requiresCommitTs = resultHasCommitTs || batchHasCommitTs;
      phase("batch_ms");
      const record =
        recorded === undefined ? undefined : { ...recorded, result: encode(validated) };
      phase("result_encode_ms");
      let pushEnvelopeJson: string | undefined;
      let pushEnvelopeNowMs: number | undefined;
      if (options.pushCall !== undefined && reads !== undefined) {
        const mutationId = options.mutationId;
        if (mutationId === undefined) {
          throw new Error("A remote push requires the local mutation ID.");
        }
        // The origin log keys the envelope by whole milliseconds; the clock reads a fractional HLC.
        pushEnvelopeNowMs = Math.floor(pushEnvelopeTimeHlc ?? store.clock.read());
        pushEnvelopeJson = JSON.stringify({
          clientRuntime: {
            schemaHash: core.schema.hash ?? "local",
            moduleGraphHash: core.moduleGraphHash,
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          mutationId,
          commitSeq: 0,
          localInserts: (batchInfo?.rootBatch.freshIds ?? []).map((fresh) => fresh.id),
          localSchedules: scheduledJobs,
          idPaths: idPathsForArgs(fn, checked),
          functionName: options.pushCall.fn,
          args: jsonValue(checked),
          resultHash: await resultHash(
            store,
            fn,
            checked,
            validated ?? null,
            mutationId,
            batchInfo?.rootBatch.freshIds ?? [],
            scheduledJobs,
            generatedUploadUrls,
            core.mergeFields,
          ),
          inserts: (batchInfo?.rootBatch.freshIds ?? []).map((fresh, ordinal) => ({
            mutationId,
            ordinal,
            table: fresh.table,
          })),
          reads: reads.bases().map(readWitness),
          mutationTime: pushEnvelopeNowMs,
          randomSeed: options.pushCall.rngSeed,
          schedules: scheduledJobs.map((_, ordinal) => ({ mutationId, ordinal })),
          uploads: generatedUploadUrls.map((_, ordinal) => ({ mutationId, ordinal })),
          afterImages: afterImages(batched().rootBatch, tables),
          merge: [],
          revisionCheckpoints: (revisionReplay?.checkpoints ?? []).map((checkpoint) => ({
            ...checkpoint,
            snapshots: checkpoint.snapshots.map((snapshot) => ({
              ...snapshot,
              bytes: convexToJson(snapshot.bytes),
            })),
          })),
        });
      }
      const commitOptions: CommitOptions =
        fn.placement === "local"
          ? { changes: "omit", source: "device", commitTs: requiresCommitTs }
          : options.mutationId !== undefined &&
              options.mutationIsFresh &&
              pushEnvelopeJson !== undefined &&
              pushEnvelopeNowMs !== undefined
            ? {
                changes: "omit",
                mutation: "push",
                mutationId: options.mutationId,
                push: {
                  json: pushEnvelopeJson,
                  nowMs: pushEnvelopeNowMs,
                  ...(afterImagesHaveCommitTs ? { afterImagesCommitTs: true as const } : {}),
                },
                source: "local",
                commitTs: requiresCommitTs,
              }
            : record === undefined
              ? { changes: "omit", mutation: "none", source: "local", commitTs: requiresCommitTs }
              : {
                  changes: "omit",
                  mutation: "terminal",
                  mutationArgs: record.args,
                  mutationIsFresh: options.mutationIsFresh === true,
                  mutationId: record.mutationId,
                  mutationName: resolved.name,
                  mutationResult: record.result,
                  ...(resultHasCommitTs ? { mutationResultCommitTs: true as const } : {}),
                  ...(pushEnvelopeJson === undefined || pushEnvelopeNowMs === undefined
                    ? {}
                    : {
                        push: {
                          json: pushEnvelopeJson,
                          nowMs: pushEnvelopeNowMs,
                          ...(afterImagesHaveCommitTs
                            ? { afterImagesCommitTs: true as const }
                            : {}),
                        },
                      }),
                  source: "local",
                  commitTs: requiresCommitTs,
                };
      if (localSchedules) batched().batch.schedules = pendingScheduleRows;
      const commit =
        oneDocWrite && store.commitOneDocWrite
          ? await store.commitOneDocWrite(oneDocWrite, commitOptions)
          : await commitSpan(
              core.trace,
              {
                writes:
                  batched().batch.docWrites.length + (batched().batch.idMappings?.length ?? 0),
                deletes: batched().batch.deletes.length,
              },
              () => store.commit(batched().batch, commitOptions),
            );
      if (requiresCommitTs && commit.commitTs === undefined) {
        throw new Error(
          "storage committed db.vars.commitTs without returning its allocated timestamp",
        );
      }
      const resolvedResult =
        commit.commitTs === undefined ? validated : pendingCommitTsRead(validated, commit.commitTs);
      if (commit.commitTs !== undefined && batchInfo !== undefined) {
        resolveBatchCommitTs(batchInfo.batch, commit.commitTs);
      }
      phase("commit_ms");
      if (pushEnvelopeJson !== undefined) wake.remote();
      if (batchInfo?.change) watch.invalidate(batchInfo.change);
      phase("notify_ms");
      for (const apply of pendingSchedules) await apply().catch(() => undefined);
      return resolvedResult;
    } catch (error) {
      if (snapshot) root.restore(snapshot);
      if (revisionReplaySnapshot && options.revisionReplay) {
        options.revisionReplay.nextCheckpointOrdinal = revisionReplaySnapshot.nextCheckpointOrdinal;
        options.revisionReplay.nextOrdinal = revisionReplaySnapshot.nextOrdinal;
        options.revisionReplay.checkpoints.length = revisionReplaySnapshot.checkpointCount;
      }
      throw error;
    }
  }
}

async function validateRevisionCreate(rows: Rows, args: Record<string, unknown>): Promise<void> {
  const current = await revisionCurrent(rows, args);
  const expected: RevisionRestoreExpectation = {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: plain(args.value) }),
  };
  if (
    current.deleted !== expected.deleted ||
    (!expected.deleted && !equals(current.value, expected.value))
  ) {
    throw new Error("rev.create must match the document visible in the current transaction.");
  }
}

async function revisionCurrent(
  rows: Rows,
  args: Record<string, unknown>,
): Promise<RevisionRestoreExpectation> {
  const table = String(args.table);
  const rowId = String(args.rowId);
  const current = await rows.get(rowId);
  return current === null
    ? { table, rowId, deleted: true }
    : { table, rowId, deleted: false, value: documentValue(current) };
}

// What the component's `rev` functions return, as their `returns` validators shape it.
function revision(value: unknown): RevisionRestoreExpectation | undefined {
  const fields = record(value) ?? {};
  const deleted = fields.deleted === true;
  const named = shaped({ table: text(fields.table), rowId: text(fields.rowId) });
  return named && { ...named, deleted, ...(!deleted && { value: plain(fields.value) }) };
}

function revisionSnapshots(value: unknown): MergeRevisionSnapshot[] {
  if (!Array.isArray(value)) throw new Error("rev.restoreRead must return snapshots.");
  return value.map((entry: unknown) => {
    const fields = record(entry) ?? {};
    const snapshot = shaped<MergeRevisionSnapshot>({
      field: text(fields.field),
      kind: MERGE_KINDS.find((candidate) => candidate === fields.kind),
      bytes: fields.bytes instanceof ArrayBuffer ? fields.bytes : undefined,
      hash: text(fields.hash),
    });
    if (snapshot === undefined) throw new Error("rev.restoreRead returned a malformed snapshot.");
    return snapshot;
  });
}

const MERGE_KINDS: readonly MergeRevisionSnapshot["kind"][] = ["text", "count", "doc", "set"];

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
