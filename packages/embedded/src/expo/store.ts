import type { StorePath } from "../storage/binding";
import type {
  BindingRemoteStartOptions,
  NativeBinding,
  NativeBlob,
  NativeClock,
  NativeDebug,
  NativeDoc,
  NativeFence,
  NativeFile,
  NativeId,
  NativeIdentity,
  NativeLedger,
  NativeMerge,
  NativeMigration,
  NativeMutation,
  NativeOrigin,
  NativeRemote,
  NativeResult,
  NativeSchedule,
  NativeUpload,
  NativeWal,
} from "../storage/native";
import type { RemoteTick } from "../storage/types";
import { decodeResponse, encodeRequest } from "./codec";
import type { NativeStoreObject } from "./runtime";

/**
 * The artifact table over the mobile bridge: every operation crosses as `invoke(path, args)`
 * where `path` is its receiver path in the table, and the native side dispatches on that same
 * path. The bridge contract pins the Rust that answers each path to these declarations.
 */
export class ExpoBinding implements NativeBinding {
  private closed = false;
  private readonly remoteReceiver: ExpoRemote;

  constructor(private readonly native: NativeStoreObject) {
    this.remoteReceiver = new ExpoRemote(this);
  }

  setup(schema: Parameters<NativeBinding["setup"]>[0]): Promise<void> {
    return this.invoke("setup", [schema]);
  }

  commit(...args: Parameters<NativeBinding["commit"]>): ReturnType<NativeBinding["commit"]> {
    return this.invoke("commit", args);
  }

  clear(): Promise<void> {
    return this.invoke("clear", []);
  }

  async close(): Promise<void> {
    if (this.closed) return;
    await this.remoteReceiver.close();
    this.closed = true;
    try {
      await this.native.close();
    } finally {
      this.native.release();
    }
  }

  clock(): NativeClock {
    return {
      read: () => {
        this.open();
        return this.native.clockRead();
      },
    };
  }

  identity(): NativeIdentity {
    return {
      read: () => this.invoke("identity.read", []),
      write: (identityKey, identityJson) =>
        this.invoke("identity.write", [identityKey, identityJson]),
    };
  }

  migration(): NativeMigration {
    return {
      prepare: (schema) => this.invoke("migration.prepare", [schema]),
      copy: (generation) => this.invoke("migration.copy", [generation]),
      bind: (schema, generation) => this.invoke("migration.bind", [schema, generation]),
      materialize: (generation) => this.invoke("migration.materialize", [generation]),
      unbind: () => this.invoke("migration.unbind", []),
      complete: (generation) => this.invoke("migration.complete", [generation]),
      finalize: (schema, generation) => this.invoke("migration.finalize", [schema, generation]),
      cutover: (schema, generation) => this.invoke("migration.cutover", [schema, generation]),
      delete: (generation) => this.invoke("migration.delete", [generation]),
      policyRead: (generation) => this.invoke("migration.policyRead", [generation]),
      policyWrite: (generation, policyJson) =>
        this.invoke("migration.policyWrite", [generation, policyJson]),
      dispositionWrite: (write) => this.invoke("migration.dispositionWrite", [write]),
    };
  }

  origin(): NativeOrigin {
    return {
      pageRead: (generation, cursorJson, pageSize) =>
        this.invoke("origin.pageRead", [generation, cursorJson, pageSize]),
    };
  }

  mutation(): NativeMutation {
    return {
      cacheRead: (call) => this.invoke("mutation.cacheRead", [call]),
      cacheWrite: (call) => this.invoke("mutation.cacheWrite", [call]),
      fail: (mutationId, error) => this.invoke("mutation.fail", [mutationId, error]),
    };
  }

  doc(): NativeDoc {
    return {
      read: (table, id, merge) => this.invoke("doc.read", [table, id, merge]),
      localFieldsRead: (table, id) => this.invoke("doc.localFieldsRead", [table, id]),
      versionRead: (table, id) => this.invoke("doc.versionRead", [table, id]),
      pageRead: (spec) => this.invoke("doc.pageRead", [spec]),
      keysRead: (spec) => this.invoke("doc.keysRead", [spec]),
      countRead: (spec) => this.invoke("doc.countRead", [spec]),
      baseRead: (table, id) => this.invoke("doc.baseRead", [table, id]),
    };
  }

  merge(): NativeMerge {
    return {
      manifestRead: (field) => this.invoke("merge.manifestRead", [field]),
      checkpointRead: (field) => this.invoke("merge.checkpointRead", [field]),
      effectRead: (field) => this.invoke("merge.effectRead", [field]),
      effectPageRead: (request) => this.invoke("merge.effectPageRead", [request]),
      changeCursor: (field) => this.invoke("merge.changeCursor", [field]),
      changeList: (request) => this.invoke("merge.changeList", [request]),
      materializationRead: (table, rowId, ops) =>
        this.invoke("merge.materializationRead", [table, rowId, ops]),
      valueRead: (field, ops) => this.invoke("merge.valueRead", [field, ops]),
      observationRead: (field) => this.invoke("merge.observationRead", [field]),
      fieldHas: (field) => this.invoke("merge.fieldHas", [field]),
      fieldRead: (field, requestJson) => this.invoke("merge.fieldRead", [field, requestJson]),
      fieldAuthor: (request, plan) => this.invoke("merge.fieldAuthor", [request, plan]),
      fieldVisibility: (request, targetGroupId, visible) =>
        this.invoke("merge.fieldVisibility", [request, targetGroupId, visible]),
    };
  }

  ledger(): NativeLedger {
    return { delete: (upToSeq) => this.invoke("ledger.delete", [upToSeq]) };
  }

  // The mobile worker folds its own WAL after idle; no commit asks the runtime for a checkpoint.
  wal(): NativeWal {
    return { write: () => this.invoke("wal.write", []), checkpointDue: () => false };
  }

  blob(): NativeBlob {
    return {
      read: (key) => this.invoke("blob.read", [key]),
      write: (key, bytes) => this.invoke("blob.write", [key, bytes]),
      delete: (key) => this.invoke("blob.delete", [key]),
    };
  }

  result(): NativeResult {
    return {
      read: (key) => this.invoke("result.read", [key]),
      write: (entry) => this.invoke("result.write", [entry]),
      delete: (key) => this.invoke("result.delete", [key]),
    };
  }

  id(): NativeId {
    return {
      write: (mapping) => this.invoke("id.write", [mapping]),
      read: (table, localId) => this.invoke("id.read", [table, localId]),
      list: (table) => this.invoke("id.list", [table]),
      delete: (table, localId) => this.invoke("id.delete", [table, localId]),
    };
  }

  file(): NativeFile {
    return {
      write: (input) => this.invoke("file.write", [input]),
      metaWrite: (metadata) => this.invoke("file.metaWrite", [metadata]),
      read: (storageId) => this.invoke("file.read", [storageId]),
      delete: (storageId) => this.invoke("file.delete", [storageId]),
    };
  }

  upload(): NativeUpload {
    return {
      write: (upload) => this.invoke("upload.write", [upload]),
      list: () => this.invoke("upload.list", []),
      leaseWrite: (args) => this.invoke("upload.leaseWrite", [args]),
      complete: (localStorageId, owner, convexId, nowMs) =>
        this.invoke("upload.complete", [localStorageId, owner, convexId, nowMs]),
      delete: (localStorageId) => this.invoke("upload.delete", [localStorageId]),
    };
  }

  schedule(): NativeSchedule {
    return {
      write: (job) => this.invoke("schedule.write", [job]),
      list: () => this.invoke("schedule.list", []),
      wakeRead: () => this.invoke("schedule.wakeRead", []),
      leaseWrite: (nowMs) => this.invoke("schedule.leaseWrite", [nowMs]),
      complete: (jobId, nowMs) => this.invoke("schedule.complete", [jobId, nowMs]),
      fail: (jobId, nowMs) => this.invoke("schedule.fail", [jobId, nowMs]),
      cancel: (jobId, nowMs) => this.invoke("schedule.cancel", [jobId, nowMs]),
    };
  }

  remote(): NativeRemote {
    return this.remoteReceiver;
  }

  fence(): NativeFence {
    return {
      write: () =>
        Promise.reject(new Error("Convex Embedded Expo storage does not fence a leader.")),
    };
  }

  debug(): NativeDebug {
    return {
      headsRead: () => this.invoke("debug.headsRead", []),
      docRead: (table, localId) => this.invoke("debug.docRead", [table, localId]),
      cursorRead: (subscription) => this.invoke("debug.cursorRead", [subscription]),
      memberRead: (subscription) => this.invoke("debug.memberRead", [subscription]),
    };
  }

  /** One crossing of the bridge: the table path and its arguments, answered as the path's type. */
  async invoke<T>(path: StorePath | RemotePollPath, args: unknown[]): Promise<T> {
    this.open();
    return decodeResponse(await this.native.call(encodeRequest(path, args)));
  }

  private open(): void {
    if (this.closed) throw new Error("Convex Embedded Expo store is closed.");
  }
}

/** The bridge's own polling operations: the remote actor's events and the auth answers to them. */
type RemotePollPath = "remote.next" | "remote.authWrite";

type RemoteBridgeEvent =
  | { kind: "auth"; id: number; forceRefreshToken: boolean }
  | { kind: "tick"; tick: RemoteTick };

/**
 * The remote receiver over the bridge: the actor runs natively, and this side polls its events,
 * answering each auth request with the host's token and forwarding each tick to the host.
 */
class ExpoRemote implements NativeRemote {
  private active = false;
  private generation = 0;
  private poll: Promise<void> | undefined;
  private pollError: unknown;
  private stop: (() => void) | undefined;

  constructor(private readonly binding: ExpoBinding) {}

  async start(options: BindingRemoteStartOptions): Promise<void> {
    if (this.active) throw new Error("Convex Embedded Expo remote is already started.");
    const { auth: _auth, notify: _notify, transport: _transport, ...nativeOptions } = options;
    await this.binding.invoke("remote.start", [nativeOptions]);
    this.pollError = undefined;
    this.active = true;
    const generation = ++this.generation;
    const stopped = new Promise<void>((resolve) => {
      this.stop = resolve;
    });
    this.poll = this.run(options, generation, stopped);
  }

  async close(): Promise<void> {
    if (!this.active) return;
    this.active = false;
    this.stop?.();
    this.stop = undefined;
    try {
      await this.binding.invoke("remote.close", []);
    } finally {
      await this.poll;
      this.poll = undefined;
      this.pollError = undefined;
    }
  }

  pull(localProgress: boolean): Promise<RemoteTick> {
    return this.invoke("remote.pull", [localProgress]);
  }

  identity(): Promise<string> {
    return this.invoke("remote.identity", []);
  }

  docPush(): ReturnType<NativeRemote["docPush"]> {
    return this.invoke("remote.docPush", []);
  }

  scopeWrite(scopeJson: string): Promise<void> {
    return this.invoke("remote.scopeWrite", [scopeJson]);
  }

  private invoke<T>(path: StorePath, args: unknown[]): Promise<T> {
    if (this.pollError) throw this.pollError;
    return this.binding.invoke(path, args);
  }

  private async run(
    options: BindingRemoteStartOptions,
    generation: number,
    stopped: Promise<void>,
  ): Promise<void> {
    const live = () => this.active && generation === this.generation;
    while (live()) {
      try {
        const events: RemoteBridgeEvent[] = await this.binding.invoke("remote.next", []);
        for (const event of events) {
          if (!live()) return;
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
          if (result.kind === "closed" || !live()) return;
          if (result.kind === "token") {
            await this.binding.invoke("remote.authWrite", [event.id, result.token, null]);
          } else {
            await this.binding.invoke("remote.authWrite", [event.id, null, message(result.error)]);
          }
        }
      } catch (error) {
        if (this.active) this.pollError = error;
        return;
      }
    }
  }
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
