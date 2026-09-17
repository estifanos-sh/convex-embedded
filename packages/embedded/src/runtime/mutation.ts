import type { GenericDataModel, UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import type { Value } from "convex/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { getTimerTime } from "../lib/time";
import type {
  CommitOptions,
  CrdtRevisionSnapshot,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  ScheduledJob,
  StoreSchema,
} from "../storage/types";
import { callSafely } from "./call";
import { decode, decodeError, encode, encodeError, equals } from "./codec";
import { namespaceStore } from "./components";
import type { DatabaseReader } from "./database";
import { emitCommit } from "./emit";
import { authService, type QueryExecutor } from "./execute";
import { createStorageService, type StorageWriterService, type UploadUrl } from "./file";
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
  type FunctionRegistry,
  type RuntimeScope,
} from "./registry";
import { createSchedulerService, type SchedulerService } from "./scheduler";
import {
  createMutationTransaction,
  type RevisionRestoreExpectation,
  type ScopedMutationTransaction,
} from "./transaction";
import type { WatchRegistry } from "./watch";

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
    snapshots: CrdtRevisionSnapshot[];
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

export interface MutationExecutor {
  run(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope?: RuntimeScope,
    options?: RunMutationOptions,
    tx?: ScopedMutationTransaction,
    argsAreNormalized?: boolean,
  ): Promise<unknown>;
}

export interface MutationPorts {
  emit: Parameters<typeof emitCommit>[0];
  enqueue<T>(this: void, task: () => Promise<T>): Promise<T>;
  functionKind(this: void, ref: FunctionReference): Promise<ScheduledFunctionKind>;
  hasEventListeners(this: void): boolean;
  moduleGraphHash: string;
  objectUrls: Map<string, string>;
  query: QueryExecutor["run"];
  registry: FunctionRegistry;
  remoteEnabled: boolean;
  rootScope: RuntimeScope;
  runSpan<T>(this: void, name: string, run: () => Promise<T>): Promise<T>;
  schemaTables: ReadonlyMap<string, StoreSchema["tables"][number]>;
  store: RuntimeStorageWriter;
  storeSchema: StoreSchema;
  uploadUrls: Map<string, UploadUrl>;
  wakeRemote(this: void): void;
  wakeScheduler(this: void, delayMs: number): void;
  watch: Pick<WatchRegistry, "invalidate" | "size">;
  withEntropySpan<T>(this: void, time: number, seed: string, run: () => T | Promise<T>): Promise<T>;
}

export function createMutationExecutor(ports: MutationPorts): MutationExecutor {
  const {
    emit,
    enqueue: enqueueMutation,
    functionKind,
    hasEventListeners,
    moduleGraphHash,
    objectUrls,
    query: runQuery,
    registry,
    remoteEnabled,
    rootScope,
    runSpan,
    schemaTables,
    store,
    storeSchema,
    uploadUrls,
    wakeRemote,
    wakeScheduler,
    watch: watchRegistry,
    withEntropySpan,
  } = ports;
  const runMutationDirect: MutationExecutor["run"] = async (
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope = rootScope,
    options: RunMutationOptions = {},
    tx?: ScopedMutationTransaction,
    argsAreNormalized = false,
  ): Promise<unknown> => {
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
    const fn = await registry.resolve(resolved.scope, resolved.name);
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
      createMutationTransaction(
        store,
        rootScope,
        fn.placement === "local" ? "local" : "replicated",
        readSetCollector?.tracker,
        fn.crdtDisclosure,
      );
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
    ): Promise<CrdtRevisionSnapshot[]> => {
      const table = String(revision.table);
      const rowId = String(revision.rowId);
      const batch = root.toBatch().rootBatch;
      return await store.crdt.materialize.read(table, rowId, batch.crdtOps ?? []);
    };
    if (componentRevision === "create" && options.revisionReplay) {
      await validateRevisionCreate(root.writer(rootScope).db, args);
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
      return await runMutationDirect(
        embeddedComponentReference("rev/createReplay"),
        { ...args, replay, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
        argsAreNormalized,
      );
    }
    const checked = await resolveMutationArgs(
      namespaceStore(store, resolved.scope.instancePath),
      fn,
      args,
      argsAreNormalized,
      tx !== undefined,
    );
    if (componentRevision === "create") {
      await validateRevisionCreate(root.writer(rootScope).db, checked);
      const snapshots = await captureRevisionSnapshots(checked);
      return await runMutationDirect(
        embeddedComponentReference("rev/createLocal"),
        { ...checked, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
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
      return await runMutationDirect(
        embeddedComponentReference("rev/retainLocal"),
        { ...checked, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
      );
    }
    const displaced =
      componentRevision === "restore"
        ? await revisionCurrent(root.writer(rootScope).db, checked)
        : undefined;
    if (componentRevision === "restore" && displaced !== undefined) {
      const target = (await runQuery(
        embeddedComponentReference("rev/get"),
        checked,
        rootScope,
        undefined,
        undefined,
        root,
        { ...options, allowInternal: true },
      )) as RevisionRestoreExpectation | null;
      if (
        target &&
        (target.deleted !== displaced.deleted || !equals(target.value, displaced.value))
      ) {
        await runMutationDirect(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          rootScope,
          { ...options, allowInternal: true },
          root,
        );
      }
    }
    if (timing) timing.prepareMs = getTimerTime() - timingPhaseStartedAt;
    timingPhaseStartedAt = timing ? getTimerTime() : 0;
    const recordsMutation =
      options.mutationId !== undefined &&
      !(options.mutationIsFresh && options.pushCall !== undefined);
    const encodedMutationArgs = recordsMutation ? encode(checked) : undefined;
    if (timing) {
      timing.argsEncodeMs = getTimerTime() - timingPhaseStartedAt;
      timingPhaseStartedAt = getTimerTime();
    }
    if (!tx && options.mutationId && store.mutation && !options.mutationIsFresh) {
      const existing = await store.mutation.write({
        args: encodedMutationArgs!,
        mutationId: options.mutationId,
        name: resolved.name,
      });
      if (timing) {
        timing.beginMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      options.onAccepted?.(options.mutationId);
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
    } else if (!tx && options.mutationId) {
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
              runQuery(childRef, childArgs, resolved.scope, undefined, resolvedWriter.db, root, {
                ...options,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            runSnapshotQuery: (
              childRef: FunctionReference,
              childArgs: Record<string, unknown> = {},
            ) =>
              runQuery(childRef, childArgs, resolved.scope, undefined, undefined, root, {
                ...options,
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
                : runMutationDirect(
                    childRef,
                    childArgs,
                    resolved.scope,
                    {
                      ...options,
                      allowInternal: true,
                      callerPlacement: fn.placement,
                      revisionReplay,
                    },
                    root,
                  ),
            get scheduler(): SchedulerService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot schedule functions.");
              }
              return (schedulerService ??= createSchedulerService(
                store,
                emit,
                {
                  kind: functionKind,
                  runMutation: (childRef, childArgs = {}) =>
                    enqueueMutation(() =>
                      runMutationDirect(childRef, childArgs, resolved.scope, {
                        ...options,
                        allowInternal: true,
                        callerPlacement: fn.placement,
                      }),
                    ),
                  runQuery: (childRef, childArgs = {}) =>
                    runQuery(
                      childRef,
                      childArgs,
                      resolved.scope,
                      undefined,
                      resolvedWriter.db,
                      root,
                      {
                        ...options,
                        allowInternal: true,
                        callerPlacement: fn.placement,
                      },
                    ),
                },
                remoteEnabled,
                wakeScheduler,
                tx ? undefined : pendingSchedules,
                scheduledJobs,
                remoteEnabled ? undefined : pendingScheduleRows,
              ));
            },
            get storage(): StorageWriterService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot access file storage.");
              }
              return (storageService ??= createStorageService(
                namespaceStore(store, resolved.scope.instancePath),
                uploadUrls,
                objectUrls,
                "writer",
                emit,
                generatedUploadUrls,
              ));
            },
          },
          checked,
        );
      const result = await (!tx && options.pushCall && pushEnvelopeTimeHlc !== undefined
        ? withEntropySpan(pushEnvelopeTimeHlc, options.pushCall.rngSeed, runHandler)
        : runHandler());
      validated = validateReturn(fn, result, true);
      if (componentRevision === "restore") {
        const revision = validated as RevisionRestoreExpectation;
        const snapshots = (await runQuery(
          embeddedComponentReference("rev/restoreRead"),
          checked,
          rootScope,
          undefined,
          undefined,
          root,
          { ...options, allowInternal: true },
        )) as CrdtRevisionSnapshot[];
        const restoredFields = new Set(snapshots.map((snapshot) => snapshot.field));
        for (const snapshot of snapshots) {
          root.writer(rootScope).crdtRestore({
            table: revision.table,
            id: revision.rowId,
            ...snapshot,
          });
        }
        const table = storeSchema.tables.find((candidate) => candidate.name === revision.table);
        for (const field of table?.crdtFields ?? []) {
          if (restoredFields.has(field.field)) continue;
          root.writer(rootScope).crdtRestore({
            table: revision.table,
            id: revision.rowId,
            field: field.field,
            kind: field.kind,
            clear: true,
          });
        }
        root.writer(rootScope).revisionRestore(revision);
        root.revisionRestore(revision);
      }
      if (timing) {
        timing.handlerMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
    } catch (error) {
      if (snapshot) root.restore(snapshot);
      if (!tx && options.mutationId && store.mutation && recordsMutation) {
        if (options.mutationIsFresh) {
          await store.mutation
            .write(
              {
                args: encodedMutationArgs!,
                mutationId: options.mutationId,
                name: resolved.name,
              },
              { fresh: true },
            )
            .catch(() => undefined);
        }
        await store.mutation.fail(options.mutationId, encodeError(error)).catch(() => undefined);
      }
      throw error;
    }
    if (tx) return validated;
    try {
      await root.validateRevisionRestores();
      const watching = watchRegistry.size() > 0;
      const localSchedules = !remoteEnabled && pendingScheduleRows.length > 0;
      const canCommitOneDocWrite =
        !watching &&
        !hasEventListeners() &&
        !!store.commitOneDocWrite &&
        !options.pushCall &&
        !localSchedules &&
        !hasPendingCommitTs(validated);
      const oneDocWrite = canCommitOneDocWrite ? root.oneDocWrite() : undefined;
      const batchInfo = oneDocWrite ? undefined : root.toBatch(watching);
      const resultHasCommitTs = hasPendingCommitTs(validated);
      const batchHasCommitTs = batchInfo?.batch.pendingCommitTs === true;
      const afterImagesHaveCommitTs =
        batchHasCommitTs === true &&
        batchInfo!.rootBatch.docWrites.some((write) => write.pendingCommitTs === true);
      const requiresCommitTs = resultHasCommitTs || batchHasCommitTs;
      if (timing) {
        timing.batchMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      const encodedMutationResult = recordsMutation ? encode(validated) : undefined;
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
        pushEnvelopeNowMs = pushEnvelopeTimeHlc ?? store.clock.read();
        pushEnvelopeJson = JSON.stringify({
          clientRuntime: {
            schemaHash: storeSchema.hash ?? "local",
            moduleGraphHash,
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          mutationId,
          commitSeq: 0,
          localInserts: (batchInfo?.rootBatch.freshIds ?? []).map((fresh) => fresh.id),
          localSchedules: scheduledJobs,
          idPaths: idPathsForArgs(fn, checked),
          functionName: options.pushCall.fn,
          args: convexToJson(checked as Value),
          resultHash: await resultHash(
            store,
            fn,
            checked,
            validated ?? null,
            mutationId,
            batchInfo?.rootBatch.freshIds ?? [],
            scheduledJobs,
            generatedUploadUrls,
            new Map(
              storeSchema.tables.map((table) => [
                table.name,
                new Set((table.crdtFields ?? []).map((field) => field.field)),
              ]),
            ),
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
          afterImages: afterImages(batchInfo!.rootBatch, schemaTables),
          crdt: [],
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
          : options.mutationId === undefined
            ? { changes: "omit", mutation: "none", source: "local", commitTs: requiresCommitTs }
            : options.mutationIsFresh &&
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
              : {
                  changes: "omit",
                  mutation: "terminal",
                  mutationArgs: encodedMutationArgs!,
                  mutationIsFresh: options.mutationIsFresh === true,
                  mutationId: options.mutationId,
                  mutationName: resolved.name,
                  mutationResult: encodedMutationResult!,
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
      if (localSchedules) batchInfo!.batch.schedules = pendingScheduleRows;
      const commit = oneDocWrite
        ? await store.commitOneDocWrite!(oneDocWrite, commitOptions)
        : await runSpan("storage.commit", () => store.commit(batchInfo!.batch, commitOptions));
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
      if (hasEventListeners()) emitCommit(emit, commit, batchInfo!.batch, "local");
      if (pushEnvelopeJson !== undefined) {
        wakeRemote();
      }
      if (watching) {
        watchRegistry.invalidate({
          dataOnlyDocIds: batchInfo!.dataOnlyDocIds ?? new Map(),
          tables: batchInfo!.dataOnlyDocIds ? new Set() : new Set(batchInfo!.touchedKeys),
        });
      }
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

  return { run: runMutationDirect };
}

async function validateRevisionCreate(
  db: DatabaseReader<GenericDataModel>,
  args: Record<string, unknown>,
): Promise<void> {
  const current = await revisionCurrent(db, args);
  const expected: RevisionRestoreExpectation = {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: args.value as Record<string, unknown> }),
  };
  if (
    current.deleted !== expected.deleted ||
    (!expected.deleted && !equals(current.value, expected.value))
  ) {
    throw new Error("rev.create must match the document visible in the current transaction.");
  }
}

async function revisionCurrent(
  db: DatabaseReader<GenericDataModel>,
  args: Record<string, unknown>,
): Promise<RevisionRestoreExpectation> {
  const table = String(args.table);
  const rowId = String(args.rowId);
  const current = (await db.get(table as never, rowId as never)) as Record<string, unknown> | null;
  return current === null
    ? { table, rowId, deleted: true }
    : { table, rowId, deleted: false, value: documentValue(current) };
}

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}
