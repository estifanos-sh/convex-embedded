import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { storageError } from "../lib/error";
import type { StoreBinding, StorePath } from "../storage/binding";
import {
  Batch,
  Bytes,
  Candidate,
  Changes,
  Checkpoint,
  Commit,
  Count,
  Deleted,
  DeviceFields,
  Doc,
  Effect,
  Execution,
  File,
  Flag,
  Head,
  Identity,
  Job,
  Keys,
  Manifest,
  Mapping,
  Mappings,
  Materialization,
  Members,
  Mutation,
  Observation,
  Op,
  Options,
  Page,
  Projection,
  Result,
  Spec,
  Step,
  Text,
  Tick,
  Upload,
  Value,
  Visibility,
} from "../storage/shape";
import { Store } from "../storage/store";
import type {
  CommitOptions,
  CommitResult,
  FieldRef,
  MergeAuthorPlan,
  MergeField,
  MergeFieldKind,
  MergeToken,
  RemoteStartOptions,
  RemoteTick,
  StoreSchema,
  WriteBatch,
} from "../storage/types";
import { decodeResponse, encodeRequest } from "./codec";
import type { NativeStoreObject } from "./module";
import { loadNativeModule } from "./native";

export async function openExpoStore(path: string): Promise<Store<ExpoStore>> {
  const native = loadNativeModule();
  try {
    return new Store(
      new ExpoStore(await native.open(path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY)),
    );
  } catch (error) {
    throw storageError(error);
  }
}

/**
 * The port over the mobile bridge: every operation crosses as `invoke(path, args)` where `path`
 * is its dotted receiver path, and the native side dispatches on that same path.
 */
export class ExpoStore implements StoreBinding {
  private closed = false;
  private remoteActive = false;
  private remoteGeneration = 0;
  private remotePoll: Promise<void> | undefined;
  private remotePollError: unknown;
  private remoteStop: (() => void) | undefined;

  constructor(private readonly native: NativeStoreObject) {}

  async setup(schema: StoreSchema): Promise<void> {
    await this.invoke("setup", [schema]);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const { shape, pendingCommitTs } = Batch.encode(batch);
    return Commit.decode(
      await this.invoke("commit", [shape, Options.encode(options, pendingCommitTs)]),
    );
  }

  async clear(): Promise<void> {
    await this.invoke("clear", []);
  }

  async close(): Promise<void> {
    if (this.closed) return;
    await this.remote.close();
    this.closed = true;
    try {
      await this.native.close();
    } finally {
      this.native.release();
    }
  }

  readonly clock: StoreBinding["clock"] = {
    read: () => {
      this.ensureOpen();
      return this.native.clockRead();
    },
  };

  readonly identity: StoreBinding["identity"] = {
    read: async () => Identity.decode(await this.invoke("identity.read", [])),
    write: async (identityKey) => {
      await this.invoke("identity.write", [identityKey]);
    },
  };

  readonly migration: StoreBinding["migration"] = {
    prepare: async (schema) => Candidate.decode(await this.invoke("migration.prepare", [schema])),
    copy: async (generation) => Step.decode(await this.invoke("migration.copy", [generation])),
    bind: async (schema, generation) => {
      await this.invoke("migration.bind", [schema, generation]);
    },
    materialize: async (generation) =>
      Step.decode(await this.invoke("migration.materialize", [generation])),
    unbind: async () => {
      await this.invoke("migration.unbind", []);
    },
    complete: async (generation) => {
      await this.invoke("migration.complete", [generation]);
    },
    finalize: async (schema, generation) => {
      await this.invoke("migration.finalize", [schema, generation]);
    },
    cutover: async (schema, generation) => {
      await this.invoke("migration.cutover", [schema, generation]);
    },
    delete: async (generation) => Step.decode(await this.invoke("migration.delete", [generation])),
    policy: {
      read: async (generation) =>
        Text.decode(await this.invoke("migration.policy.read", [generation]), "policy state"),
      write: async (generation, policyJson) =>
        Flag.decode(
          await this.invoke("migration.policy.write", [generation, policyJson]),
          "policy written",
        ),
    },
    disposition: {
      write: async (generation, identityKey, kind, recordKey, migrationId, reason, discard) => {
        await this.invoke("migration.disposition.write", [
          generation,
          identityKey,
          kind,
          recordKey,
          migrationId,
          reason,
          discard,
        ]);
      },
    },
  };

  readonly origin: StoreBinding["origin"] = {
    page: {
      read: async (generation, cursorJson, pageSize) =>
        Text.decode(
          await this.invoke("origin.page.read", [generation, cursorJson, pageSize]),
          "origin page",
        ),
    },
  };

  readonly mutation: StoreBinding["mutation"] = {
    write: async (call, options) =>
      Mutation.decode(await this.invoke("mutation.write", [call, options?.fresh === true])),
    fail: async (mutationId, error) => {
      await this.invoke("mutation.fail", [mutationId, error]);
    },
  };

  readonly doc: StoreBinding["doc"] = {
    read: async (table, id, merge) => Doc.decode(await this.invoke("doc.read", [table, id, merge])),
    version: {
      read: async (table, id) =>
        Count.maybe(await this.invoke("doc.version.read", [table, id]), "document version"),
    },
    page: {
      read: async (spec) => Page.decode(await this.invoke("doc.page.read", [Spec.encode(spec)])),
    },
    count: {
      read: async (spec) =>
        Count.maybe(await this.invoke("doc.count.read", [Spec.count(spec)]), "document count") ??
        null,
    },
    base: {
      read: async (table, id) => Doc.decode(await this.invoke("doc.base.read", [table, id])),
    },
    commit: (commit, options) => {
      const row = { table: commit.docWrite.table, id: commit.docWrite.id };
      return this.commit(
        {
          docWrites: [commit.docWrite],
          deletes: [],
          freshIds: commit.fresh ? [row] : [],
          dataOnlyIds: commit.dataOnly ? [row] : [],
        },
        options,
      );
    },
  };

  readonly local: StoreBinding["local"] = {
    fields: {
      read: async (table, id) =>
        DeviceFields.decode(await this.invoke("local.fields.read", [table, id])),
    },
  };

  readonly key: StoreBinding["key"] = {
    page: {
      read: async (spec) => Keys.decode(await this.invoke("key.page.read", [Spec.encode(spec)])),
    },
  };

  readonly merge: StoreBinding["merge"] = {
    manifest: {
      read: async (at) => Manifest.decode(await this.invoke("merge.manifest.read", [at])),
    },
    checkpoint: {
      read: async (at, epoch) =>
        Checkpoint.decode(await this.invoke("merge.checkpoint.read", [at, epoch])),
    },
    effect: {
      read: async (at, effectId) =>
        Effect.decode(await this.invoke("merge.effect.read", [at, effectId])),
      page: {
        read: async (request) =>
          Effect.page(await this.invoke("merge.effect.page.read", [request])),
      },
    },
    materialize: {
      read: async (table, rowId, ops) =>
        Materialization.decode(
          await this.invoke("merge.materialize.read", [
            table,
            rowId,
            ops?.map((op) => Op.encode(op)),
          ]),
        ),
    },
    observation: {
      read: async (at) => Observation.decode(await this.invoke("merge.observation.read", [at])),
    },
    value: {
      read: async (at, ops) =>
        Value.decode(await this.invoke("merge.value.read", [at, ops?.map((op) => Op.encode(op))])),
    },
    field: (at) => new ExpoMergeField(this, at),
    change: {
      list: async (at, page) => Changes.decode(await this.invoke("merge.change.list", [at, page])),
      cursor: async (at) =>
        Text.decode(await this.invoke("merge.change.cursor", [at]), "change cursor"),
    },
  };

  readonly ledger: StoreBinding["ledger"] = {
    delete: async (upToSeq) => Deleted.decode(await this.invoke("ledger.delete", [upToSeq])),
  };

  readonly wal: StoreBinding["wal"] = {
    write: async () => {
      await this.invoke("wal.write", []);
    },
    // The mobile worker folds its own WAL after idle; no commit asks the runtime for a checkpoint.
    checkpointDue: () => false,
  };

  readonly blob: StoreBinding["blob"] = {
    read: async (key) => Bytes.maybe(await this.invoke("blob.read", [key]), "blob"),
    write: async (key, bytes) => {
      await this.invoke("blob.write", [key, bytes]);
    },
    delete: async (key) => {
      await this.invoke("blob.delete", [key]);
    },
  };

  readonly result: StoreBinding["result"] = {
    read: async (key) => Result.decode(await this.invoke("result.read", [key])),
    write: async (entry) =>
      Flag.decode(await this.invoke("result.write", [entry]), "result written"),
    delete: async (key) => {
      await this.invoke("result.delete", [key]);
    },
  };

  readonly id: StoreBinding["id"] = {
    write: async (mapping) => {
      await this.invoke("id.write", [Mapping.encode(mapping)]);
    },
    read: async (table, localId) => Mapping.maybe(await this.invoke("id.read", [table, localId])),
    page: { read: async (table) => Mappings.decode(await this.invoke("id.page.read", [table])) },
    delete: async (table, localId) => {
      await this.invoke("id.delete", [table, localId]);
    },
  };

  readonly file: StoreBinding["file"] = {
    write: async (input) => {
      await this.invoke("file.write", [File.store(input)]);
    },
    meta: {
      write: async (metadata) => {
        await this.invoke("file.meta.write", [File.encode(metadata)]);
      },
    },
    read: async (storageId) => File.decode(await this.invoke("file.read", [storageId])),
    delete: async (storageId) => {
      await this.invoke("file.delete", [storageId]);
    },
  };

  readonly upload: StoreBinding["upload"] = {
    write: async (upload) => {
      await this.invoke("upload.write", [Upload.encode(upload)]);
    },
    read: async () => Upload.list(await this.invoke("upload.read", [])),
    lease: {
      write: async (args) => Upload.decode(await this.invoke("upload.lease.write", [args])),
    },
    complete: async (localStorageId, owner, convexId, nowMs) =>
      Flag.decode(
        await this.invoke("upload.complete", [localStorageId, owner, convexId, nowMs]),
        "upload completed",
      ),
    delete: async (localStorageId) => {
      await this.invoke("upload.delete", [localStorageId]);
    },
  };

  readonly schedule: StoreBinding["schedule"] = {
    write: async (job) => {
      await this.invoke("schedule.write", [Job.encode(job)]);
    },
    read: async () => Job.list(await this.invoke("schedule.read", [])),
    wake: {
      read: async () => Count.maybe(await this.invoke("schedule.wake.read", []), "schedule wake"),
    },
    lease: {
      write: async (nowMs) => Job.decode(await this.invoke("schedule.lease.write", [nowMs])),
    },
    complete: async (jobId, nowMs) =>
      Job.decode(await this.invoke("schedule.complete", [jobId, nowMs])),
    fail: async (jobId, nowMs) => Job.decode(await this.invoke("schedule.fail", [jobId, nowMs])),
    cancel: async (jobId, nowMs) =>
      Job.decode(await this.invoke("schedule.cancel", [jobId, nowMs])),
  };

  readonly remote: StoreBinding["remote"] = {
    start: async (options) => {
      this.ensureOpen();
      if (this.remoteActive) throw new Error("Convex Embedded Expo remote is already started.");
      const {
        auth: _auth,
        notify: _notify,
        storeChanged: _storeChanged,
        transport: _transport,
        ...nativeOptions
      } = options;
      await this.invoke("remote.start", [nativeOptions]);
      this.remotePollError = undefined;
      this.remoteActive = true;
      const generation = ++this.remoteGeneration;
      let stop: (() => void) | undefined;
      const stopped = new Promise<void>((resolve) => {
        stop = resolve;
      });
      this.remoteStop = stop;
      this.remotePoll = this.pollRemote(options, generation, stopped);
    },
    close: async () => {
      if (!this.remoteActive) return;
      this.remoteActive = false;
      this.remoteStop?.();
      this.remoteStop = undefined;
      try {
        await this.invoke("remote.close", []);
      } finally {
        await this.remotePoll;
        this.remotePoll = undefined;
        this.remotePollError = undefined;
      }
    },
    pull: async () => Tick.decode(await this.invokeRemote("remote.pull", [])),
    identity: async () => Identity.remote(await this.invokeRemote("remote.identity", [])),
    doc: { push: async () => Tick.push(await this.invokeRemote("remote.doc.push", [])) },
    scope: {
      write: async (scope) => {
        await this.invokeRemote("remote.scope.write", [JSON.stringify(scope)]);
      },
    },
  };

  readonly leader: StoreBinding["leader"] = {
    fence: {
      write: () =>
        Promise.reject(new Error("Convex Embedded Expo storage does not fence a leader.")),
    },
  };

  readonly debug: StoreBinding["debug"] = {
    heads: { read: async () => Head.list(await this.invoke("debug.heads.read", [])) },
    doc: {
      read: async (table, localId) =>
        Projection.decode(await this.invoke("debug.doc.read", [table, localId])),
    },
    cursor: {
      read: async (subscription) =>
        Text.maybe(await this.invoke("debug.cursor.read", [subscription]), "remote cursor"),
    },
    member: {
      read: async (subscription) =>
        Members.decode(await this.invoke("debug.member.read", [subscription])),
    },
  };

  /** One crossing of the bridge: the port path and its encoded arguments, answered raw. */
  async invoke(path: StorePath | RemotePollPath, args: unknown[]): Promise<unknown> {
    this.ensureOpen();
    return decodeResponse(await this.native.call(encodeRequest(path, args)));
  }

  private async invokeRemote(path: StorePath, args: unknown[]): Promise<unknown> {
    if (this.remotePollError) throw this.remotePollError;
    return await this.invoke(path, args);
  }

  private async pollRemote(
    options: RemoteStartOptions,
    generation: number,
    stopped: Promise<void>,
  ): Promise<void> {
    while (this.remoteActive && generation === this.remoteGeneration) {
      try {
        const events = remoteEvents(await this.invoke("remote.next", []));
        for (const event of events) {
          if (!this.remoteActive || generation !== this.remoteGeneration) return;
          if (event.kind === "tick") {
            options.notify?.(event.tick);
            continue;
          }
          const auth = Promise.resolve()
            .then(() => options.auth?.({ forceRefreshToken: event.forceRefreshToken }))
            .then(
              (token) => ({ kind: "token" as const, token: token ?? null }),
              (error: unknown) => ({ error, kind: "error" as const }),
            );
          const result = await Promise.race([
            auth,
            stopped.then(() => ({ kind: "closed" as const })),
          ]);
          if (
            result.kind === "closed" ||
            !this.remoteActive ||
            generation !== this.remoteGeneration
          ) {
            return;
          }
          if (result.kind === "token") {
            await this.invoke("remote.auth.write", [event.id, result.token, null]);
          } else {
            await this.invoke("remote.auth.write", [event.id, null, errorMessage(result.error)]);
          }
        }
      } catch (error) {
        if (this.remoteActive) this.remotePollError = error;
        return;
      }
    }
  }

  private ensureOpen(): void {
    if (this.closed) throw new Error("Convex Embedded Expo store is closed.");
  }
}

/** One field's engine over the bridge; the field travels first in every argument list. */
export class ExpoMergeField implements MergeField {
  constructor(
    private readonly store: ExpoStore,
    private readonly at: FieldRef,
  ) {}

  async has(): Promise<boolean> {
    return Flag.decode(await this.store.invoke("merge.field.has", [this.at]), "field pending");
  }

  async read(request: string): Promise<string | undefined> {
    return Text.maybe(
      await this.store.invoke("merge.field.read", [this.at, request]),
      "materialized read",
    );
  }

  async author(kind: MergeFieldKind, plan: MergeAuthorPlan) {
    return Execution.decode(await this.store.invoke("merge.field.author", [this.at, kind, plan]));
  }

  async visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return Visibility.decode(
      await this.store.invoke("merge.field.visibility", [this.at, kind, targetGroupId, visible]),
    );
  }
}

/** The bridge's own polling operations: the remote actor's events and the auth answers to them. */
type RemotePollPath = "remote.next" | "remote.auth.write";

type RemoteBridgeEvent =
  | { kind: "auth"; id: number; forceRefreshToken: boolean }
  | { kind: "tick"; tick: RemoteTick };

function remoteEvents(input: unknown): RemoteBridgeEvent[] {
  if (!Array.isArray(input)) throw new Error("Convex Embedded Expo remote events are not a list.");
  return input.map((entry): RemoteBridgeEvent => {
    const event = fields(entry);
    if (event.kind === "tick") return { kind: "tick", tick: Tick.decode(event.tick) };
    if (event.kind === "auth" && typeof event.id === "number")
      return { kind: "auth", id: event.id, forceRefreshToken: event.forceRefreshToken === true };
    throw new Error("Convex Embedded Expo remote event is invalid.");
  });
}

function fields(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value))
    throw new Error("Convex Embedded Expo remote event is not an object.");
  return Object.fromEntries(Object.entries(value));
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
