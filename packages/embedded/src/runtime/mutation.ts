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
import { convexToJson } from "convex/values";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { record, shaped, text } from "../lib/record";
import { getTimerTime } from "../lib/time";
import type {
  CommitOptions,
  MergeRevisionSnapshot,
  ScheduledFunctionKind,
  ScheduledJob,
} from "../storage/types";
import { mapped, type Writer } from "./database";
import { owner } from "./doc";
import { Pointer } from "../lib/pointer";
import { validatorIdValues } from "../schema/id";
import type { Core } from "./core";
import type { Queries } from "./execute";
import { FileWriter } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { afterImages, ReadSet, resultHash } from "./push-envelope";
import { Hosting } from "./hosting";
import { embeddedComponentReference, Registry, type RuntimeScope } from "./registry";
import { Scheduler } from "./scheduler";
import { functionName } from "./service";
import { Transaction, type RevisionRestore } from "./transaction";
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
    snapshots: MergeRevisionSnapshot[];
    revision?: Record<string, unknown>;
    /** Where `revision` names a local id, which the push maps to its hosted one. */
    idPaths?: string[];
  }>;
}

interface RunMutationPushCall {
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
  kind(this: void, ref: FunctionReference): Promise<ScheduledFunctionKind>;
  wake: { scheduler(this: void, delayMs: number): void; remote(this: void): void };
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
    const { core, deps } = this;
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
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "mutation", options);
    if (fn.placement === "remote") {
      throw new EmbeddedUnsupportedError(
        `${Registry.describe(ref)} is remote-only and cannot execute in the local runtime.`,
      );
    }
    // A device-placement mutation never pushes and records nothing to answer a retry with, so it
    // builds neither a push envelope nor a mutation record, whatever its caller sent.
    const device = fn.placement === "local";
    const pushCall = device ? undefined : options.pushCall;
    const reads =
      !tx && pushCall ? new ReadSet(new Hosting(core.store, core.scope.schema)) : undefined;
    const root =
      tx ??
      new Transaction(core, {
        placement: fn.placement === "local" ? "local" : "replicated",
        tracker: reads,
        disclosure: fn.mergeDisclosure,
      });
    const mark = tx?.mark();
    const replay = options.revisionReplay;
    const replayMark = replay && {
      checkpointCount: replay.checkpoints.length,
      nextCheckpointOrdinal: replay.nextCheckpointOrdinal,
    };
    const db = root.writer(resolved.scope);
    const nested = { ...options, scope: core.scope, tx: root, allowInternal: true };
    // The component's revision functions run over the local store's native merge state: the
    // runtime folds the snapshots they retain and applies the ones they restore.
    const revision =
      resolved.scope.instancePath === "embedded" && resolved.name.startsWith("rev:")
        ? resolved.name.slice(4)
        : undefined;
    // A snapshot holds the mutation's own writes so far, as a read of the row there does.
    const snapshots = async (row: Record<string, unknown>): Promise<MergeRevisionSnapshot[]> => {
      const [table, rowId] = [String(row.table), String(row.rowId)];
      return await store.merge.materialize.read(table, rowId, [
        ...root.staged(core.scope).mergeOpsOf(table, rowId),
        ...(await root.writer(core.scope).preview(table, rowId)),
      ]);
    };
    let checked = await fn.resolve(store, args, {
      checked: argsChecked,
      pending: tx !== undefined,
    });
    if (revision === "create" || revision === "retain") {
      const taken = await snapshots(checked);
      if (revision === "create") {
        const current = await revisionCurrent(root.writer(core.scope), checked, core.scope);
        const expected = plainRevision(revisionRestore(checked), core.scope);
        if (
          current.deleted !== expected.deleted ||
          (!expected.deleted && !Value.equal(current.value, expected.value))
        ) {
          throw new EmbeddedInvalidArgumentError(
            "rev.create must match the document visible in the current transaction.",
          );
        }
      }
      const ordinal = replay?.nextCheckpointOrdinal;
      if (replay) {
        replay.checkpoints.push({
          ordinal: replay.nextCheckpointOrdinal,
          operation: revision,
          rowId: String(checked.rowId),
          table: String(checked.table),
          snapshots: taken,
        });
        replay.nextCheckpointOrdinal += 1;
      }
      // A revision holds the row's plain fields, its collaborative ones as the snapshots taken
      // here, as the deployment's replay of it holds them.
      const plain = plainRevision(revisionRestore(checked), core.scope);
      checked = {
        ...checked,
        ...(plain.deleted ? {} : { value: plain.value }),
        snapshots: taken,
        ...(replay && ordinal !== undefined
          ? {
              replay: { createdAt: replay.createdAt, mutationId: replay.mutationId, ordinal },
            }
          : {}),
      };
    } else if (revision === "restore") {
      const displaced = await revisionCurrent(root.writer(core.scope), checked, core.scope);
      const held = record(await query.run(embeddedComponentReference("rev/get"), checked, nested));
      const target = revisionRestore(held ?? {});
      if (
        target.table !== "" &&
        !refused(held) &&
        (target.deleted !== displaced.deleted || !Value.equal(target.value, displaced.value))
      ) {
        await this.run(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          { ...nested, argsChecked: false },
        );
      }
    }
    phase("prepare_ms");
    // A recorded mutation carries its encoded arguments from here to its terminal commit.
    const recorded =
      !device &&
      options.mutationId !== undefined &&
      !(options.mutationIsFresh && pushCall !== undefined)
        ? { mutationId: options.mutationId, args: Value.check(checked) }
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
        return existing.result ?? null;
      }
      if (existing.status === "failed") {
        throw Failure.decode(existing.error ?? `mutation failed: ${options.mutationId}`);
      }
      if (existing.status === "rejected") {
        throw new MutationRejectedError(recorded.mutationId, existing.error);
      }
    } else if (!tx && options.mutationId !== undefined) {
      options.onAccepted?.(options.mutationId);
    }
    phaseAt = getTimerTime();
    let validated: unknown;
    const pendingEffects: Array<() => Promise<void>> = [];
    const pendingScheduleRows: ScheduledJob[] = [];
    const scheduledJobs: string[] = [];
    const generatedUploadUrls: string[] = [];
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
      const child = {
        ...options,
        scope: resolved.scope,
        allowInternal: true,
        callerPlacement: fn.placement,
      };
      const runQuery = (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
        query.run(childRef, childArgs, { ...child, tx: root });
      const scheduler = (): Scheduler =>
        (schedulerService ??= new Scheduler(
          core,
          {
            kind: deps.kind,
            mutation: (childRef, childArgs = {}) =>
              core.queue(() =>
                this.run(childRef, childArgs, { ...child, tx: undefined, argsChecked: false }),
              ),
            query: runQuery,
          },
          {
            wake: wake.scheduler,
            pending: tx ? undefined : pendingEffects,
            scheduled: scheduledJobs,
            pendingRows: core.remoteEnabled ? undefined : pendingScheduleRows,
          },
        ));
      const runHandler = () =>
        fn.handler(
          {
            auth: { getUserIdentity: async () => options.auth ?? null },
            db,
            meta: {},
            runQuery,
            runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              fn.placement === "replicated" && Registry.path(childRef) === null
                ? Promise.reject(
                    new EmbeddedUnsupportedError(
                      "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
                    ),
                  )
                : this.run(childRef, childArgs, {
                    ...child,
                    tx: root,
                    argsChecked: false,
                    revisionReplay,
                  }),
            get scheduler(): Scheduler {
              if (fn.placement === "local") {
                throw new EmbeddedUnsupportedError("Local functions cannot schedule functions.");
              }
              return scheduler();
            },
            get storage(): FileWriter {
              if (fn.placement === "local") {
                throw new EmbeddedUnsupportedError("Local functions cannot access file storage.");
              }
              return (storageService ??= new FileWriter(
                core,
                generatedUploadUrls,
                tx ? undefined : pendingEffects,
              ));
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
            snapshots: [],
            revision: local,
            idPaths: localIdPaths(core.scope, local),
          });
          replay.nextCheckpointOrdinal += 1;
        }
      } else if (revision === "restore") {
        const restored = revisionRestore(record(validated) ?? {});
        if (restored.table === "")
          throw new EmbeddedInvalidArgumentError("rev.restore must return the revision.");
        const taken = revisionSnapshots(
          await query.run(embeddedComponentReference("rev/restoreRead"), checked, nested),
        );
        const staged = root.staged(core.scope);
        const restoredFields = new Set(taken.map((snapshot) => snapshot.field));
        for (const snapshot of taken) {
          staged.push(staged.mergeRestores, {
            table: restored.table,
            id: restored.rowId,
            ...snapshot,
          });
        }
        for (const field of core.scope.schema.get(restored.table)?.mergeFields ?? []) {
          if (restoredFields.has(field.field)) continue;
          staged.push(staged.mergeRestores, {
            table: restored.table,
            id: restored.rowId,
            field: field.field,
            kind: field.kind,
            clear: true,
          });
        }
        staged.revision(restored.rowId, restored);
      }
      phase("handler_ms");
    } catch (error) {
      if (mark !== undefined) root.rewind(mark);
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
        await store.mutation
          .fail(recorded.mutationId, Failure.encode(error))
          .catch(() => undefined);
      }
      throw error;
    }
    if (tx) return validated;
    try {
      root.validateRevisionRestores();
      const watching = watch.observed;
      const localSchedules = !core.remoteEnabled && pendingScheduleRows.length > 0;
      const canCommitOneDocWrite =
        !watching &&
        !core.trace.observed &&
        !!store.doc.commit &&
        !pushCall &&
        !localSchedules &&
        !Value.pending(validated);
      const oneDocWrite = canCommitOneDocWrite ? root.oneDocWrite() : undefined;
      const batchInfo = oneDocWrite ? undefined : root.batch(watching);
      // Everything a one-document commit skips reads the batch through here, so a path that
      // reaches the batch on the fast path fails loudly instead of dereferencing nothing.
      const batched = () => {
        if (batchInfo === undefined)
          throw new EmbeddedInvariantError("a one-document commit has no batch");
        return batchInfo;
      };
      const resultHasCommitTs = Value.pending(validated);
      const batchHasCommitTs = batchInfo?.batch.pendingCommitTs === true;
      const afterImagesHaveCommitTs =
        batchHasCommitTs &&
        batched().rootBatch.docWrites.some((write) => write.pendingCommitTs === true);
      const requiresCommitTs = resultHasCommitTs || batchHasCommitTs;
      phase("batch_ms");
      const recordedResult =
        recorded === undefined ? undefined : { ...recorded, result: Value.check(validated) };
      phase("result_encode_ms");
      let pushEnvelopeJson: string | undefined;
      let pushEnvelopeNowMs: number | undefined;
      if (pushCall !== undefined && reads !== undefined) {
        const mutationId = options.mutationId;
        if (mutationId === undefined) {
          throw new EmbeddedInvariantError("A remote push requires the local mutation ID.");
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
          idPaths: fn.idPaths(checked),
          functionName: pushCall.fn,
          args: Value.json(checked),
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
            localId: fresh.id,
          })),
          reads: await reads.witnesses(),
          mutationTime: pushEnvelopeNowMs,
          randomSeed: pushCall.rngSeed,
          schedules: scheduledJobs.map((_, ordinal) => ({ mutationId, ordinal })),
          uploads: generatedUploadUrls.map((_, ordinal) => ({ mutationId, ordinal })),
          afterImages: afterImages(
            batched().rootBatch,
            core.scope.schema,
            root.staged(core.scope).patches.values(),
          ),
          merge: [],
          revisionCheckpoints: (revisionReplay?.checkpoints ?? []).map((checkpoint) => ({
            ...checkpoint,
            ...(checkpoint.revision === undefined
              ? {}
              : { revision: convexToJson(Value.check(checkpoint.revision)) }),
            snapshots: checkpoint.snapshots.map((snapshot) => ({
              ...snapshot,
              bytes: convexToJson(snapshot.bytes),
            })),
          })),
        });
      }
      const push =
        pushEnvelopeJson === undefined || pushEnvelopeNowMs === undefined
          ? undefined
          : {
              json: pushEnvelopeJson,
              nowMs: pushEnvelopeNowMs,
              ...(afterImagesHaveCommitTs ? { afterImagesCommitTs: true as const } : {}),
            };
      const commitTs = requiresCommitTs;
      const commitOptions: CommitOptions =
        fn.placement === "local"
          ? { changes: "omit", source: "device", commitTs }
          : options.mutationId !== undefined && options.mutationIsFresh && push !== undefined
            ? {
                changes: "omit",
                source: "local",
                commitTs,
                mutation: "push",
                mutationId: options.mutationId,
                push,
              }
            : recordedResult === undefined
              ? { changes: "omit", source: "local", commitTs, mutation: "none" }
              : {
                  changes: "omit",
                  source: "local",
                  commitTs,
                  mutation: "terminal",
                  mutationArgs: recordedResult.args,
                  mutationIsFresh: options.mutationIsFresh === true,
                  mutationId: recordedResult.mutationId,
                  mutationName: resolved.name,
                  mutationResult: recordedResult.result,
                  ...(resultHasCommitTs ? { mutationResultCommitTs: true as const } : {}),
                  ...(push === undefined ? {} : { push }),
                };
      if (localSchedules) batched().batch.schedules = pendingScheduleRows;
      const commit =
        oneDocWrite && store.doc.commit
          ? await store.doc.commit(oneDocWrite, commitOptions)
          : await core.trace.commit(
              {
                writes:
                  batched().batch.docWrites.length + (batched().batch.idMappings?.length ?? 0),
                deletes: batched().batch.deletes.length,
              },
              () => store.commit(batched().batch, commitOptions),
            );
      if (requiresCommitTs && commit.commitTs === undefined) {
        throw new EmbeddedInvariantError(
          "storage committed db.vars.commitTs without returning its allocated timestamp",
        );
      }
      const resolvedResult =
        commit.commitTs === undefined ? validated : Value.resolve(validated, commit.commitTs);
      if (commit.commitTs !== undefined && batchInfo !== undefined) {
        Transaction.resolve(batchInfo.batch, commit.commitTs);
      }
      phase("commit_ms");
      if (pushEnvelopeJson !== undefined) wake.remote();
      if (batchInfo?.change) watch.invalidate(batchInfo.change);
      phase("notify_ms");
      for (const apply of pendingEffects) await apply().catch(() => undefined);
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

/** The row a revision names as the transaction sees it now: its plain value, or its absence. */
/** `revision` with its collaborative fields left to its snapshots. */
function plainRevision(revision: RevisionRestore, scope: RuntimeScope): RevisionRestore {
  if (revision.deleted || revision.value === undefined) return revision;
  const merged = new Set(
    (scope.schema.get(revision.table)?.mergeFields ?? []).map(({ field }) => field),
  );
  const value = Object.fromEntries(
    Object.entries(revision.value).filter(([key]) => !merged.has(key)),
  );
  return { ...revision, value };
}

/** The row as a revision of it holds it: its plain fields, its collaborative ones being snapshots. */
async function revisionCurrent(
  db: Writer<GenericDataModel>,
  args: Record<string, unknown>,
  scope: RuntimeScope,
): Promise<RevisionRestore> {
  const table = String(args.table);
  const rowId = String(args.rowId);
  const current = await db.get(rowId);
  if (current === null) return { table, rowId, deleted: true };
  const merged = new Set((scope.schema.get(table)?.mergeFields ?? []).map(({ field }) => field));
  const value = Object.fromEntries(
    Object.entries(current).filter(([key]) => !key.startsWith("_") && !merged.has(key)),
  );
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

function refused(revision: Record<string, unknown> | undefined): boolean {
  return revision?.origin === "conflict" || revision?.origin === "rejected";
}

/** The revision with each id its table's validator types mapped to this replica's local one. */
async function localRevision(
  core: Core,
  revision: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  const value = record(revision.value);
  const document = core.scope.schema.get(String(revision.table))?.document;
  if (value === undefined || document === undefined) return revision;
  let local: unknown = value;
  for (const { path, table, id } of validatorIdValues(document, value)) {
    if (owner(id) !== undefined) continue;
    const found = await mapped(core.store, table, id);
    if (found !== undefined) local = Pointer.write(local, path, found);
  }
  return { ...revision, value: local };
}

function localIdPaths(scope: RuntimeScope, revision: Record<string, unknown>): string[] {
  const document = scope.schema.get(String(revision.table))?.document;
  if (document === undefined) return [];
  return validatorIdValues(document, revision.value)
    .filter(({ id }) => owner(id) !== undefined)
    .map(({ path }) => `/value${path}`);
}

function revisionSnapshots(value: unknown): MergeRevisionSnapshot[] {
  if (!Array.isArray(value))
    throw new EmbeddedInvariantError("rev.restoreRead must return snapshots.");
  return value.map((entry: unknown) => {
    const fields = record(entry) ?? {};
    const snapshot = shaped<MergeRevisionSnapshot>({
      field: text(fields.field),
      kind: MERGE_KINDS.find((candidate) => candidate === fields.kind),
      bytes: fields.bytes instanceof ArrayBuffer ? fields.bytes : undefined,
      hash: text(fields.hash),
    });
    if (snapshot === undefined)
      throw new EmbeddedInvariantError("rev.restoreRead returned a malformed snapshot.");
    return snapshot;
  });
}

const MERGE_KINDS: readonly MergeRevisionSnapshot["kind"][] = ["text", "count", "doc", "set"];
