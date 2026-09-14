import type { UserIdentity } from "convex/server";

import { EmbeddedClosedError, EmbeddedError } from "../lib/error";
import type { DiagnosticEventListener, EmbeddedRemoteEvent } from "../runtime/events";
import type { FunctionReference } from "../runtime/functions";
import type { OpenCrdtFieldBackend } from "../runtime/field";
import type {
  Runner,
  RunnerDevtoolsRequest,
  RunnerRoute,
  RunMutationOptions,
  RunOptions,
  StopOnUpdate,
} from "../runtime/runner";
import type { RemoteIdentity, RemoteMutationSettlement } from "../storage/types";
import { subscribe } from "./listener";
import type { WorkerRunner } from "./proxy";

export interface BrowserRunnerHandle {
  close(): Promise<void> | void;
  closeNow(): Promise<void> | void;
  eagerRunner: WorkerRunner;
  runner: WorkerRunner | Promise<WorkerRunner>;
}

interface RetainedWatch {
  args: Record<string, unknown>;
  callback(value: unknown): void;
  generation: number;
  onError(error: unknown): void;
  options: RunOptions;
  ref: FunctionReference;
  stop?: StopOnUpdate;
  stopped: boolean;
}

export class BrowserLifecycleRunner implements Runner {
  private active: BrowserRunnerHandle | undefined;
  private closed = false;
  private eventStop: StopOnUpdate | undefined;
  private settlementStop: StopOnUpdate | undefined;
  private generation = 0;
  private readonly listeners = new Set<DiagnosticEventListener>();
  private readonly settlementListeners = new Set<
    (event: EmbeddedRemoteEvent, settlements: readonly RemoteMutationSettlement[]) => void
  >();
  private networkOnline: boolean | undefined;
  private failedRecoveryUsed = false;
  private replacement: Promise<void> | undefined;
  private temporaryStorage = false;
  private suspended = false;
  private readonly watches = new Set<RetainedWatch>();

  constructor(private readonly open: () => BrowserRunnerHandle) {
    const active = this.open();
    this.active = active;
    this.bindEvents(active);
  }

  get localConfigured(): boolean {
    return this.active?.eagerRunner.localConfigured === true;
  }

  readonly identity = {
    read: async (): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined> =>
      await (await this.current()).identity.read(),
    write: async (identityKey: string): Promise<void> => {
      await (await this.current()).identity.write(identityKey);
    },
  };

  readonly remote = {
    identity: {
      read: async (): Promise<RemoteIdentity | undefined> =>
        await (await this.current()).remote.identity.read(),
    },
    network: {
      write: async (online: boolean): Promise<void> => {
        this.networkOnline = online;
        const active = this.active;
        if (!active || this.suspended || this.closed) return;
        await active.eagerRunner.remote.network.write(online);
      },
    },
    scope: {
      write: async (): Promise<void> => {
        await (await this.current()).remote.scope.write();
      },
    },
  };

  readonly doc = {
    read: async (table: string, id: string, field: string): Promise<ArrayBuffer | undefined> =>
      await (await this.current()).doc.read(table, id, field),
  };

  readonly field = {
    open: async (...args: Parameters<OpenCrdtFieldBackend>) =>
      await (await this.current()).field.open(...args),
  };

  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute> {
    return await (await this.current()).route(ref, args, kind);
  }

  async runQuery(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return await (await this.current()).runQuery(ref, args, options);
  }

  async runMutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    return await (await this.current()).runMutation(ref, args, options);
  }

  async runAction(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return await (await this.current()).runAction(ref, args, options);
  }

  async handleUpload(url: string, blob: Blob): Promise<{ storageId: string }> {
    return await (await this.current()).handleUpload(url, blob);
  }

  async devtools(request: RunnerDevtoolsRequest): Promise<unknown> {
    return await (await this.current()).devtools(request);
  }

  subscribeEvents(listener: DiagnosticEventListener): StopOnUpdate {
    return subscribe(this.listeners, listener);
  }

  subscribeRemoteSettlements(
    listener: (
      event: EmbeddedRemoteEvent,
      settlements: readonly RemoteMutationSettlement[],
    ) => void,
  ): StopOnUpdate {
    return subscribe(this.settlementListeners, listener);
  }

  invalidate(_changedTables: string[], _source: "local" | "remote"): void {
    this.active?.eagerRunner.invalidate();
  }

  rerunResults(_keys: string[]): void {
    this.active?.eagerRunner.rerunResults();
  }

  onUpdate(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: (value: unknown) => void,
    onError: (error: unknown) => void = () => undefined,
    options: RunOptions = {},
  ): StopOnUpdate {
    this.ensureOpen();
    const watch: RetainedWatch = {
      args,
      callback,
      generation: this.generation,
      onError,
      options,
      ref,
      stopped: false,
    };
    this.watches.add(watch);
    const active = this.active;
    if (active && !this.suspended) this.attachWatch(watch, active.eagerRunner);
    return () => {
      if (watch.stopped) return;
      watch.stopped = true;
      watch.stop?.();
      watch.stop = undefined;
      this.watches.delete(watch);
    };
  }

  suspend(): void {
    if (this.closed || this.suspended) return;
    this.suspended = true;
    this.generation += 1;
    this.eventStop?.();
    this.eventStop = undefined;
    this.settlementStop?.();
    this.settlementStop = undefined;
    for (const watch of this.watches) {
      watch.stop?.();
      watch.stop = undefined;
    }
    if (this.temporaryStorage) return;
    const active = this.active;
    this.active = undefined;
    void active?.closeNow();
  }

  async resume(): Promise<void> {
    if (this.closed || !this.suspended) return;
    this.suspended = false;
    const generation = ++this.generation;
    if (this.temporaryStorage) {
      const active = this.active;
      if (!active) return;
      this.bindEvents(active);
      for (const watch of this.watches) this.attachWatch(watch, active.eagerRunner);
      if (this.networkOnline !== undefined) {
        await active.eagerRunner.remote.network.write(this.networkOnline);
      }
      return;
    }
    const active = this.open();
    this.active = active;
    this.bindEvents(active);
    for (const watch of this.watches) this.attachWatch(watch, active.eagerRunner);
    try {
      const runner = await active.runner;
      if (this.closed || this.suspended || this.generation !== generation) return;
      if (this.networkOnline !== undefined) {
        await runner.remote.network.write(this.networkOnline);
      }
    } catch {
      if (this.generation !== generation || this.closed) return;
      this.suspended = true;
      this.active = undefined;
      this.eventStop?.();
      this.eventStop = undefined;
      this.settlementStop?.();
      this.settlementStop = undefined;
      void active.closeNow();
      for (const watch of this.watches) watch.stop = undefined;
    }
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    this.suspended = false;
    this.generation += 1;
    this.eventStop?.();
    this.eventStop = undefined;
    this.settlementStop?.();
    this.settlementStop = undefined;
    for (const watch of this.watches) {
      watch.stopped = true;
      watch.stop?.();
    }
    this.watches.clear();
    const active = this.active;
    const replacement = this.replacement;
    this.active = undefined;
    await active?.close();
    await replacement;
  }

  private attachWatch(watch: RetainedWatch, runner: WorkerRunner): void {
    if (watch.stopped) return;
    watch.stop?.();
    const generation = this.generation;
    watch.generation = generation;
    watch.stop = runner.onUpdate(
      watch.ref,
      watch.args,
      (value) => {
        if (!watch.stopped && !this.suspended && watch.generation === generation) {
          watch.callback(value);
        }
      },
      (error) => {
        if (!watch.stopped && !this.suspended && watch.generation === generation) {
          watch.onError(error);
        }
      },
      watch.options,
    );
  }

  private bindEvents(active: BrowserRunnerHandle): void {
    this.eventStop?.();
    this.settlementStop?.();
    const generation = this.generation;
    this.eventStop = active.eagerRunner.subscribeEvents((event) => {
      if (this.suspended || this.closed || generation !== this.generation) return;
      if (event.type === "runtime" && event.degradation === "temporary-storage") {
        this.temporaryStorage = true;
      }
      for (const listener of Array.from(this.listeners)) {
        try {
          listener(event);
        } catch (error) {
          queueMicrotask(() => {
            throw error;
          });
        }
      }
      if (
        event.type === "runtime" &&
        event.degradation === "failed" &&
        event.error?.startsWith("embedded store instance wedged on ")
      ) {
        this.recoverFailedGeneration(active, generation);
      }
    });
    this.settlementStop = active.eagerRunner.subscribeRemoteSettlements?.((event, settlements) => {
      if (this.suspended || this.closed || generation !== this.generation) return;
      for (const listener of Array.from(this.settlementListeners)) {
        try {
          listener(event, settlements);
        } catch (error) {
          queueMicrotask(() => {
            throw error;
          });
        }
      }
    });
  }

  private recoverFailedGeneration(failed: BrowserRunnerHandle, generation: number): void {
    if (
      this.closed ||
      this.suspended ||
      this.temporaryStorage ||
      this.failedRecoveryUsed ||
      this.generation !== generation ||
      this.active !== failed
    ) {
      return;
    }
    this.failedRecoveryUsed = true;
    this.generation += 1;
    this.eventStop?.();
    this.eventStop = undefined;
    this.settlementStop?.();
    this.settlementStop = undefined;
    for (const watch of this.watches) {
      watch.stop?.();
      watch.stop = undefined;
    }
    this.active = undefined;
    const replacementGeneration = this.generation;
    let replacement: Promise<void>;
    replacement = Promise.resolve(failed.closeNow())
      .catch(() => undefined)
      .then(async () => {
        if (
          this.closed ||
          this.suspended ||
          this.generation !== replacementGeneration ||
          this.active !== undefined
        ) {
          return;
        }
        const active = this.open();
        this.active = active;
        this.bindEvents(active);
        for (const watch of this.watches) this.attachWatch(watch, active.eagerRunner);
        const runner = await active.runner;
        if (
          this.closed ||
          this.suspended ||
          this.generation !== replacementGeneration ||
          this.active !== active ||
          this.networkOnline === undefined
        ) {
          return;
        }
        await runner.remote.network.write(this.networkOnline);
      })
      .catch(() => undefined)
      .finally(() => {
        if (this.replacement === replacement) this.replacement = undefined;
      });
    this.replacement = replacement;
  }

  private async current(): Promise<WorkerRunner> {
    this.ensureOpen();
    while (true) {
      const active = this.active;
      if (!active) {
        const replacement = this.replacement;
        if (!this.suspended && replacement) {
          await replacement;
          continue;
        }
      }
      if (!active || this.suspended) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "ConvexEmbeddedClient browser runtime is suspended.",
        );
      }
      try {
        return await active.runner;
      } catch (error) {
        if (!this.closed && !this.suspended && this.active !== active) continue;
        throw error;
      }
    }
  }

  private ensureOpen(): void {
    if (this.closed) throw new EmbeddedClosedError();
  }
}

type PageLifecycleEvent = "freeze" | "pagehide" | "pageshow" | "resume" | "visibilitychange";

interface PageLifecycleGlobal {
  addEventListener?: (
    type: PageLifecycleEvent,
    callback: (event: { persisted?: boolean }) => void,
  ) => void;
  document?: {
    addEventListener?: (
      type: "visibilitychange",
      callback: (event: { persisted?: boolean }) => void,
    ) => void;
    removeEventListener?: (
      type: "visibilitychange",
      callback: (event: { persisted?: boolean }) => void,
    ) => void;
    visibilityState?: string;
  };
  removeEventListener?: (
    type: PageLifecycleEvent,
    callback: (event: { persisted?: boolean }) => void,
  ) => void;
}

export function installPageLifecycle(
  suspend: () => void,
  resume: () => void,
  global: PageLifecycleGlobal = globalThis as typeof globalThis & PageLifecycleGlobal,
): () => void {
  if (
    typeof global.addEventListener !== "function" ||
    typeof global.removeEventListener !== "function"
  ) {
    return () => undefined;
  }
  const onVisibilityChange = () => {
    if (global.document?.visibilityState === "visible") resume();
  };
  global.addEventListener("freeze", suspend);
  global.addEventListener("pagehide", suspend);
  global.addEventListener("pageshow", resume);
  global.addEventListener("resume", resume);
  global.document?.addEventListener?.("visibilitychange", onVisibilityChange);
  return () => {
    global.removeEventListener?.("freeze", suspend);
    global.removeEventListener?.("pagehide", suspend);
    global.removeEventListener?.("pageshow", resume);
    global.removeEventListener?.("resume", resume);
    global.document?.removeEventListener?.("visibilitychange", onVisibilityChange);
  };
}
