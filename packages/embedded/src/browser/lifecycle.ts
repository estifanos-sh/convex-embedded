import type { UserIdentity } from "convex/server";

import { EmbeddedClosedError, EmbeddedError } from "../lib/error";
import type { DiagnosticEventListener, EmbeddedRemoteEvent } from "../runtime/events";
import { createTrace } from "../runtime/trace";
import type { FunctionReference } from "../runtime/functions";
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
  closeNow(): void;
  runner: WorkerRunner;
}

interface RetainedWatch {
  args: Record<string, unknown>;
  callback(value: unknown): void;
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
  private temporaryStorage = false;
  private suspended = false;
  private readonly watches = new Set<RetainedWatch>();

  constructor(private readonly open: () => BrowserRunnerHandle) {
    const active = this.open();
    this.active = active;
    this.bindEvents(active);
  }

  get local(): Runner["local"] {
    return { configured: this.active?.runner.local.configured === true };
  }

  readonly identity = {
    read: async (): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined> =>
      await this.current().identity.read(),
    write: async (identityKey: string): Promise<void> => {
      await this.current().identity.write(identityKey);
    },
  };

  readonly remote = {
    identity: {
      read: async (): Promise<RemoteIdentity | undefined> =>
        await this.current().remote.identity.read(),
    },
    network: {
      write: async (online: boolean): Promise<void> => {
        this.networkOnline = online;
        const active = this.active;
        if (!active || this.suspended || this.closed) return;
        await active.runner.remote.network.write(online);
      },
    },
    scope: {
      write: async (): Promise<void> => {
        await this.current().remote.scope.write();
      },
    },
  };

  readonly doc = {
    read: async (table: string, id: string, field: string): Promise<ArrayBuffer | undefined> =>
      await this.current().doc.read(table, id, field),
  };

  readonly field: NonNullable<Runner["field"]> = {
    open: (address, apply) => this.current().field.open(address, apply),
    settled: (rejected: boolean) => {
      if (this.closed || this.suspended) return;
      this.active?.runner.field?.settled(rejected);
    },
  };

  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute> {
    return await this.current().route(ref, args, kind);
  }

  async query(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return await this.current().query(ref, args, options);
  }

  async mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    return await this.current().mutation(ref, args, options);
  }

  async action(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunOptions = {},
  ): Promise<unknown> {
    return await this.current().action(ref, args, options);
  }

  async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    return await this.current().upload(url, blob);
  }

  async devtools(request: RunnerDevtoolsRequest): Promise<unknown> {
    return await this.current().devtools(request);
  }

  readonly events = {
    subscribe: (listener: DiagnosticEventListener): StopOnUpdate =>
      subscribe(this.listeners, listener),
  };

  readonly trace = createTrace("page");

  readonly changes = { subscribe: (): StopOnUpdate => () => undefined };

  readonly settlements = {
    subscribe: (
      listener: (
        event: EmbeddedRemoteEvent,
        settlements: readonly RemoteMutationSettlement[],
      ) => void,
    ): StopOnUpdate => subscribe(this.settlementListeners, listener),
  };

  invalidate(_changedTables: string[], _source: "local" | "remote"): void {
    this.active?.runner.invalidate();
  }

  rerun(_keys: string[]): void {
    this.active?.runner.rerun();
  }

  watch(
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
      onError,
      options,
      ref,
      stopped: false,
    };
    this.watches.add(watch);
    const active = this.active;
    if (active && !this.suspended) this.attachWatch(watch, active.runner);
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
    active?.closeNow();
  }

  async resume(): Promise<void> {
    if (this.closed || !this.suspended) return;
    this.suspended = false;
    const generation = ++this.generation;
    const active = this.temporaryStorage ? this.active : this.open();
    if (!active) return;
    this.active = active;
    this.bindEvents(active);
    for (const watch of this.watches) this.attachWatch(watch, active.runner);
    try {
      const runner = active.runner;
      if (this.closed || this.suspended || this.generation !== generation) return;
      if (this.networkOnline !== undefined) {
        await runner.remote.network.write(this.networkOnline);
      }
    } catch {
      if (this.generation !== generation || this.closed || this.temporaryStorage) return;
      this.suspended = true;
      this.active = undefined;
      this.eventStop?.();
      this.eventStop = undefined;
      this.settlementStop?.();
      this.settlementStop = undefined;
      active.closeNow();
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
    this.active = undefined;
    await active?.close();
  }

  private attachWatch(watch: RetainedWatch, runner: WorkerRunner): void {
    if (watch.stopped) return;
    watch.stop?.();
    const generation = this.generation;
    watch.stop = runner.watch(
      watch.ref,
      watch.args,
      (value) => {
        if (!watch.stopped && !this.suspended && this.generation === generation) {
          watch.callback(value);
        }
      },
      (error) => {
        if (!watch.stopped && !this.suspended && this.generation === generation) {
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
    this.eventStop = active.runner.events.subscribe((event) => {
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
    });
    this.settlementStop = active.runner.settlements?.subscribe((event, settlements) => {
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

  private current(): WorkerRunner {
    this.ensureOpen();
    const active = this.active;
    if (!active || this.suspended) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "ConvexEmbeddedClient browser runtime is suspended.",
      );
    }
    return active.runner;
  }

  private ensureOpen(): void {
    if (this.closed) throw new EmbeddedClosedError();
  }
}

type PageLifecycleEvent = "freeze" | "pagehide" | "pageshow" | "resume";

interface PageLifecycleGlobal {
  addEventListener?: (type: PageLifecycleEvent, callback: () => void) => void;
  removeEventListener?: (type: PageLifecycleEvent, callback: () => void) => void;
}

export function installPageLifecycle(
  suspend: () => void,
  resume: () => void,
  global: PageLifecycleGlobal = globalThis,
): () => void {
  if (
    typeof global.addEventListener !== "function" ||
    typeof global.removeEventListener !== "function"
  ) {
    return () => undefined;
  }
  global.addEventListener("freeze", suspend);
  global.addEventListener("pagehide", suspend);
  global.addEventListener("pageshow", resume);
  global.addEventListener("resume", resume);
  return () => {
    global.removeEventListener?.("freeze", suspend);
    global.removeEventListener?.("pagehide", suspend);
    global.removeEventListener?.("pageshow", resume);
    global.removeEventListener?.("resume", resume);
  };
}
