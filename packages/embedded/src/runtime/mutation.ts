import type { UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { record, text } from "../lib/record";
import { getTimerTime } from "../lib/time";
import type {
  CommitOptions,
  MergeRevisionSnapshot,
  ScheduledFunctionKind,
  ScheduledJob,
} from "../storage/types";
import { callSafely } from "./call";
import { decode, decodeError, encode, encodeError, equals, jsonValue, plain } from "./codec";
import { namespaceStore } from "./components";
import type { createWriter } from "./database";

type Rows = ReturnType<typeof createWriter>["rows"];
import { emitCommit } from "./emit";
import type { Core } from "./core";
import { authService, type QueryExecutor } from "./execute";
import { createStorageService, type StorageWriterService } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { hasPendingCommitTs, pendingCommitTsRead } from "./pending";
import { afterImages, createReadSetCollector, readWitness, resultHash } from "./push-envelope";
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
import { createSchedulerService, type SchedulerService } from "./scheduler";
import {
  createMutationTransaction,
  type RevisionRestoreExpectation,
  type ScopedMutationTransaction,
} from "./transaction";
import type { Watch } from "./watch";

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
  onTiming?(this: void, timing: import("./events").EmbeddedMutationTiming): void;
  pushCall?: RunMutationPushCall;
  revisionReplay?: RevisionReplay;
}

export type RunMutationTiming = import("./events").EmbeddedMutationTiming;

export interface MutationRun extends RunMutationOptions {
  scope?: RuntimeScope;
  tx?: ScopedMutationTransaction;
  argsChecked?: boolean;
}

export interface MutationExecutor {
  run(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    options?: MutationRun,
  ): Promise<unknown>;
}

export interface MutationDeps {
  query: QueryExecutor;
  watch: Pick<Watch, "invalidate" | "size">;
  kind(this: void, ref: FunctionReference): Promise<ScheduledFunctionKind>;
  wake: { scheduler(this: void, delayMs: number): void; remote(this: void): void };
}

export function createMutationExecutor(core: Core, deps: MutationDeps): MutationExecutor {
  const { store } = core;
  const { query, watch, wake } = deps;
  const tables = new Map(core.schema.tables.map((table) => [table.name, table]));
  const run: MutationExecutor["run"] = async (ref, args, options = {}) => {
    const { scope = core.scope, tx, argsChecked = false } = options;
    const timing =
      !tx && options.onTiming
        ? {
            argsEncodeMs: 0,
            batchMs: 0,
            beginMs: 0,
            commitMs: 0,
            handlerMs: 0,
            mutationId: options.mutationId !== undefined,
            notifyMs: 0,
            prepareMs: 0,
            resultEncodeMs: 0,
            totalMs: 0,
          }
        : undefined;
    const timingStartedAt = timing ? getTimerTime() : 0;
    let timingPhaseStartedAt = timingStartedAt;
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
    const readSetCollector = !tx && options.pushCall ? createReadSetCollector() : undefined;
    const root =
      tx ??
      createMutationTransaction(core, {
        placement: fn.placement === "local" ? "local" : "replicated",
        tracker: readSetCollector?.tracker,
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
      return await run(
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
      return await run(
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
      return await run(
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
        await run(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          { ...options, scope: core.scope, tx: root, allowInternal: true, argsChecked: false },
        );
      }
    }
    if (timing) timing.prepareMs = getTimerTime() - timingPhaseStartedAt;
    timingPhaseStartedAt = timing ? getTimerTime() : 0;
    // A recorded mutation carries its encoded arguments from here to its terminal commit.
    const recorded =
      options.mutationId !== undefined &&
      !(options.mutationIsFresh && options.pushCall !== undefined)
        ? { mutationId: options.mutationId, args: encode(checked) }
        : undefined;
    if (timing) {
      timing.argsEncodeMs = getTimerTime() - timingPhaseStartedAt;
      timingPhaseStartedAt = getTimerTime();
    }
    if (!tx && recorded !== undefined && store.mutation && !options.mutationIsFresh) {
      const existing = await store.mutation.write({
        args: recorded.args,
        mutationId: recorded.mutationId,
        name: resolved.name,
      });
      if (timing) {
        timing.beginMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      options.onAccepted?.(recorded.mutationId);
      if (existing.status === "committed") {
        if (timing) {
          timing.totalMs = getTimerTime() - timingStartedAt;
          options.onTiming?.(timing);
        }
        return existing.result === undefined ? null : decode(existing.result);
      }
      if (existing.status === "failed") {
        throw decodeError(existing.error ?? `mutation failed: ${options.mutationId}`);
      }
    } else if (!tx && options.mutationId !== undefined) {
      options.onAccepted?.(options.mutationId);
    }
    if (timing && timing.beginMs === 0) timingPhaseStartedAt = getTimerTime();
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
                : run(childRef, childArgs, {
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
              return (schedulerService ??= createSchedulerService(
                core,
                {
                  kind: deps.kind,
                  mutation: (childRef, childArgs = {}) =>
                    core.queue(() =>
                      run(childRef, childArgs, {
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
            },
            get storage(): StorageWriterService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot access file storage.");
              }
              return (storageService ??= createStorageService(core, "writer", {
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
        for (const field of core.table(restored.table)?.mergeFields ?? []) {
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
      if (timing) {
        timing.handlerMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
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
      const watching = watch.size > 0;
      const localSchedules = !core.remoteEnabled && pendingScheduleRows.length > 0;
      const canCommitOneDocWrite =
        !watching &&
        !core.listening &&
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
      if (timing) {
        timing.batchMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      const record =
        recorded === undefined ? undefined : { ...recorded, result: encode(validated) };
      if (timing) {
        timing.resultEncodeMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      let pushEnvelopeJson: string | undefined;
      let pushEnvelopeNowMs: number | undefined;
      if (options.pushCall !== undefined && readSetCollector !== undefined) {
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
          reads: readSetCollector.readSet().map(readWitness),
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
          : await core.span("storage.commit", () => store.commit(batched().batch, commitOptions));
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
      if (timing) {
        timing.commitMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      if (core.listening) emitCommit(core.emit, commit, batched().batch, "local");
      if (pushEnvelopeJson !== undefined) wake.remote();
      if (batchInfo?.change) watch.invalidate(batchInfo.change);
      if (timing) {
        timing.notifyMs = getTimerTime() - timingPhaseStartedAt;
        timing.totalMs = getTimerTime() - timingStartedAt;
        callSafely(() => options.onTiming?.(timing));
      }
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
  };

  return { run };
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
  const fields = record(value);
  const table = fields && text(fields.table);
  const rowId = fields && text(fields.rowId);
  if (fields === undefined || table === undefined || rowId === undefined) return undefined;
  const deleted = fields.deleted === true;
  return { table, rowId, deleted, ...(deleted ? {} : { value: plain(fields.value) }) };
}

function revisionSnapshots(value: unknown): MergeRevisionSnapshot[] {
  if (!Array.isArray(value)) throw new Error("rev.restoreRead must return snapshots.");
  return value.map((entry: unknown) => {
    const fields = record(entry);
    const field = fields && text(fields.field);
    const hash = fields && text(fields.hash);
    const kind = MERGE_KINDS.find((candidate) => candidate === fields?.kind);
    if (!fields || field === undefined || hash === undefined || kind === undefined) {
      throw new Error("rev.restoreRead returned a malformed snapshot.");
    }
    if (!(fields.bytes instanceof ArrayBuffer)) {
      throw new Error("rev.restoreRead returned a malformed snapshot.");
    }
    return { field, kind, bytes: fields.bytes, hash };
  });
}

const MERGE_KINDS: readonly MergeRevisionSnapshot["kind"][] = ["text", "count", "doc", "set"];

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
