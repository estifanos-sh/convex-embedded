import {
  createEmbeddedAuthState,
  EmbeddedClient,
  type LocalSetupAction,
  type EmbeddedAuthState,
} from "../runtime/client";
import { localGraphHash, localReferenceName } from "../local/internal";
import { createRuntimeIdentity } from "./identity";
import { storageOwnerLockName } from "./coordinator/protocol";
import { requestStoragePersistence } from "./opfs";
import {
  BrowserLifecycleRunner,
  type BrowserRunnerHandle,
  installPageLifecycle,
} from "./lifecycle";
import { WorkerRunner } from "./proxy";
import type { EmbeddedWorkerSource, RuntimeIdentity } from "./protocol";
import type { LocalModuleMap } from "../runtime/runner";
import { browserStoragePath } from "./storage";

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorkerSource);

export type {
  AuthTokenFetcher,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationCause,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
  EmbeddedRetainedRevision,
  Watch,
} from "../runtime/client";
export type { ConvexEmbeddedSchema } from "../schema/define";

export interface ConvexEmbeddedClientOptions {
  url?: string;

  readonly __convexEmbeddedClientOptionsBrand?: never;
}

interface CachedBrowserRuntime {
  closeTimer?: ReturnType<typeof setTimeout>;
  refs: number;
  ready: Promise<WorkerRunner>;
  runner: WorkerRunner;
  ownership: BrowserStorageOwnership;
}

const localRuntimeCache = new Map<string, CachedBrowserRuntime>();
const LOCAL_RUNTIME_IDLE_CLOSE_MS = 1_000;
const BROWSER_WORKER_INIT_TIMEOUT_MS = 15_000;
let browserLocalModules: LocalModuleMap | undefined;

export function setBrowserLocalModules(modules: LocalModuleMap | undefined): void {
  browserLocalModules = modules;
}

export class ConvexEmbeddedClient extends EmbeddedClient {
  private readonly setSetup: (setup: { graphHash: string; reference: string } | undefined) => void;
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const authState = createEmbeddedAuthState();
    let browserSetup: { graphHash: string; reference: string } | undefined;
    super({
      authState,
      hosted: options.url === undefined ? undefined : { url: options.url },
      start: async () => {
        if (browserSetup !== undefined) await validateBrowserSetupReference(browserSetup);
        assertDedicatedWorkerSupport();
        requestStoragePersistence();
        const storagePath = browserStoragePath();
        const identity: RuntimeIdentity = {
          ...createRuntimeIdentity(),
          ...(browserSetup === undefined
            ? {}
            : {
                setupGraphHash: browserSetup.graphHash,
                setupReference: browserSetup.reference,
              }),
        };
        const runtime = new BrowserLifecycleRunner(() =>
          defaultBrowserRuntime(options, authState, identity, storagePath, browserSetup),
        );
        const cleanupLifecycle = installPageLifecycle(
          () => runtime.suspend(),
          () => void runtime.resume(),
        );
        const cleanupNetwork =
          options.url === undefined
            ? () => undefined
            : installBrowserNetworkLifecycle(options.url, (online) => {
                void runtime.remote.network.write(online).catch(() => undefined);
              });
        return {
          close: async () => {
            cleanupLifecycle();
            cleanupNetwork();
            await runtime.close();
          },
          eagerRunner: runtime,
          runner: runtime,
          authState,
          hosted: options.url === undefined ? undefined : { url: options.url },
          remoteConfigured: options.url !== undefined,
        };
      },
    });
    this.setSetup = (setup) => {
      browserSetup = setup;
    };
  }

  protected override configureOpen(setup: LocalSetupAction | undefined): void {
    if (setup === undefined) return;
    const graphHash = localGraphHash(setup)!;
    if (graphHash !== createRuntimeIdentity().moduleGraphHash) {
      throw new Error(
        "Candidate setup does not match the loaded browser module graph. Import it from this application build.",
      );
    }
    this.setSetup({
      graphHash,
      reference: localReferenceName(setup)!,
    });
  }
}

async function validateBrowserSetupReference(
  setup: { graphHash: string; reference: string } | undefined,
): Promise<void> {
  if (setup === undefined) return;
  const separator = setup.reference.lastIndexOf(":");
  const moduleId = separator < 0 ? "" : setup.reference.slice(0, separator);
  const exportName = separator < 0 ? "" : setup.reference.slice(separator + 1);
  const load = browserLocalModules?.[moduleId];
  if (load === undefined || exportName.length === 0) {
    throw new Error(
      `Candidate setup ${setup.reference} is not registered in the loaded browser module graph.`,
    );
  }
  const loaded = (await load()) as Record<string, unknown>;
  const value = loaded[exportName];
  if (localReferenceName(value) !== setup.reference || localGraphHash(value) !== setup.graphHash) {
    throw new Error(
      `Candidate setup ${setup.reference} does not match the loaded browser module graph.`,
    );
  }
}

function defaultBrowserRuntime(
  options: ConvexEmbeddedClientOptions,
  authState: EmbeddedAuthState,
  identity: RuntimeIdentity,
  storagePath: string,
  setup: { graphHash: string; reference: string } | undefined,
): BrowserRunnerHandle {
  const remote = options.url === undefined ? undefined : { url: options.url };
  if (remote === undefined) {
    return cachedLocalBrowserRuntime(identity, storagePath, setup);
  }
  const ownership = createBrowserStorageOwnership(identity);
  const runner = new WorkerRunner(defaultRuntimeWorker(), {
    identity,
    initTimeoutMs: BROWSER_WORKER_INIT_TIMEOUT_MS,
    onDispose: () => ownership.close(),
    remote,
    remoteAuth: async (args) => (await authState.fetchToken?.(args)) ?? null,
    storagePath,
    storageOwner: ownership.initial,
    setup,
  });
  let stopTemporaryStorage: (() => void) | undefined;
  stopTemporaryStorage = runner.subscribeEvents((event) => {
    if (event.type !== "runtime" || event.degradation !== "temporary-storage") return;
    ownership.close();
    stopTemporaryStorage?.();
    stopTemporaryStorage = undefined;
  });
  ownership.bind(
    () => {
      void runner.storage.owner.write().catch(() => runner.terminate());
    },
    () => runner.terminate(),
  );
  void runner.initialized().catch(() => runner.terminate());
  return {
    close: async () => {
      stopTemporaryStorage?.();
      await runner.close();
      ownership.close();
    },
    closeNow: () => {
      stopTemporaryStorage?.();
      runner.terminate();
      ownership.close();
    },
    eagerRunner: runner,
    runner,
  };
}

interface PageLockManager {
  request<T>(
    name: string,
    options: { ifAvailable: true },
    callback: (lock: object | null) => T | Promise<T>,
  ): Promise<T>;
  request<T>(
    name: string,
    options: { signal: AbortSignal },
    callback: (lock: object) => T | Promise<T>,
  ): Promise<T>;
}

interface BrowserStorageOwnership {
  initial: Promise<boolean>;
  bind(acquired: () => void, lost: (error: unknown) => void): void;
  close(): void;
}

export function createBrowserStorageOwnership(
  identity: RuntimeIdentity,
  locks: PageLockManager | undefined = (globalThis as { navigator?: { locks?: PageLockManager } })
    .navigator?.locks,
): BrowserStorageOwnership {
  let resolveInitial!: (owner: boolean) => void;
  let rejectInitial!: (error: unknown) => void;
  const initial = new Promise<boolean>((resolve, reject) => {
    resolveInitial = resolve;
    rejectInitial = reject;
  });
  if (!locks) {
    rejectInitial(new Error("ConvexEmbeddedClient browser runtime requires Web Locks support."));
    return { bind: () => undefined, close: () => undefined, initial };
  }

  const name = storageOwnerLockName(identity);
  const queued = new AbortController();
  let acquiredListener: (() => void) | undefined;
  let lostListener: ((error: unknown) => void) | undefined;
  let pendingAcquire = false;
  let initialSettled = false;
  let closed = false;
  let release: (() => void) | undefined;

  const settleInitial = (owner: boolean) => {
    if (initialSettled) return;
    initialSettled = true;
    resolveInitial(owner);
  };
  const hold = async () => {
    if (closed) return;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    if (!initialSettled) settleInitial(true);
    else if (acquiredListener) acquiredListener();
    else pendingAcquire = true;
    await held;
    release = undefined;
  };
  const fail = (error: unknown) => {
    if (closed) return;
    if (!initialSettled) {
      initialSettled = true;
      rejectInitial(error);
    } else {
      lostListener?.(error);
    }
  };
  const wait = () => {
    if (closed) return;
    void locks.request(name, { signal: queued.signal }, hold).catch(fail);
  };
  void locks
    .request(name, { ifAvailable: true }, async (lock) => {
      if (lock === null) {
        settleInitial(false);
        return;
      }
      await hold();
    })
    .then(() => {
      if (!closed && release === undefined) wait();
    })
    .catch(fail);

  return {
    bind: (acquired, lost) => {
      acquiredListener = acquired;
      lostListener = lost;
      if (pendingAcquire) {
        pendingAcquire = false;
        acquired();
      }
    },
    close: () => {
      if (closed) return;
      closed = true;
      if (!initialSettled) {
        initialSettled = true;
        rejectInitial(new Error("ConvexEmbeddedClient browser storage ownership closed."));
      }
      queued.abort();
      release?.();
    },
    initial,
  };
}

function cachedLocalBrowserRuntime(
  identity: RuntimeIdentity,
  storagePath: string,
  setup: { graphHash: string; reference: string } | undefined,
): BrowserRunnerHandle {
  const key = localRuntimeCacheKey(identity, storagePath, setup);
  let cached = localRuntimeCache.get(key);
  if (!cached) {
    const ownership = createBrowserStorageOwnership(identity);
    const runner = new WorkerRunner(defaultRuntimeWorker(), {
      identity,
      initTimeoutMs: BROWSER_WORKER_INIT_TIMEOUT_MS,
      onDispose: () => ownership.close(),
      storagePath,
      storageOwner: ownership.initial,
      setup,
    });
    let stopTemporaryStorage: (() => void) | undefined;
    stopTemporaryStorage = runner.subscribeEvents((event) => {
      if (event.type !== "runtime" || event.degradation !== "temporary-storage") return;
      ownership.close();
      stopTemporaryStorage?.();
      stopTemporaryStorage = undefined;
    });
    ownership.bind(
      () => {
        void runner.storage.owner.write().catch(() => runner.terminate());
      },
      () => runner.terminate(),
    );
    const created: CachedBrowserRuntime = {
      ownership,
      ready: Promise.resolve(runner),
      refs: 0,
      runner,
    };
    created.ready = runner.initialized().then(
      () => runner,
      (error) => {
        if (localRuntimeCache.get(key) === created) localRuntimeCache.delete(key);
        if (created.closeTimer !== undefined) clearTimeout(created.closeTimer);
        created.closeTimer = undefined;
        runner.terminate();
        ownership.close();
        throw error;
      },
    );
    void created.ready.catch(() => undefined);
    cached = created;
    localRuntimeCache.set(key, created);
  }
  if (cached.closeTimer !== undefined) {
    clearTimeout(cached.closeTimer);
    cached.closeTimer = undefined;
  }
  cached.refs += 1;
  let released = false;
  const release = (immediate: boolean) => {
    if (released) return;
    released = true;
    cached.refs = Math.max(0, cached.refs - 1);
    if (cached.refs > 0) return;
    const close = (immediate = false) => {
      if (cached.refs > 0) return;
      localRuntimeCache.delete(key);
      if (immediate) cached.runner.terminate();
      else void cached.runner.close();
      cached.ownership.close();
    };
    if (immediate) {
      if (cached.closeTimer !== undefined) clearTimeout(cached.closeTimer);
      cached.closeTimer = undefined;
      close(true);
      return;
    }
    cached.closeTimer = setTimeout(close, LOCAL_RUNTIME_IDLE_CLOSE_MS);
  };
  return {
    close: () => release(false),
    closeNow: () => release(true),
    eagerRunner: cached.runner,
    runner: cached.ready,
  };
}

function localRuntimeCacheKey(
  identity: RuntimeIdentity,
  storagePath: string,
  setup: { graphHash: string; reference: string } | undefined,
): string {
  return [
    identity.schemaHash,
    identity.moduleGraphHash,
    identity.contractId,
    identity.packageVersion,
    identity.storageId,
    identity.storageBindingId,
    storagePath,
    setup?.reference ?? "",
    setup?.graphHash ?? "",
  ].join("|");
}

function defaultRuntimeWorker(): EmbeddedWorkerSource {
  assertDedicatedWorkerSupport();
  const WorkerConstructor = Worker as Exclude<typeof Worker, undefined>;
  return new WorkerConstructor(new URL("./browser-embedded.mjs", import.meta.url), {
    name: "convex-embedded",
    type: "module",
  });
}

function assertDedicatedWorkerSupport(): void {
  if (typeof Worker === "undefined") {
    throw new Error(
      "ConvexEmbeddedClient browser runtime requires Dedicated Worker support. This browser cannot run @estifanos-sh/convex-embedded/browser.",
    );
  }
}

interface BrowserNetworkGlobal {
  addEventListener?: (type: "online" | "offline", callback: () => void) => void;
  fetch?: typeof fetch;
  navigator?: { onLine?: boolean };
  removeEventListener?: (type: "online" | "offline", callback: () => void) => void;
}

const OFFLINE_HINT_PROBE_MS = 5_000;
const OFFLINE_HINT_RELEASE_MS = 60_000;

export function installBrowserNetworkLifecycle(
  _remoteUrl: string,
  write: (online: boolean) => void,
  global: BrowserNetworkGlobal = globalThis as typeof globalThis & BrowserNetworkGlobal,
): () => void {
  if (
    typeof global.addEventListener !== "function" ||
    typeof global.removeEventListener !== "function"
  ) {
    return () => undefined;
  }
  let damped = false;
  let probe: ReturnType<typeof setInterval> | undefined;
  let release: ReturnType<typeof setTimeout> | undefined;
  const disarm = () => {
    if (probe !== undefined) clearInterval(probe);
    if (release !== undefined) clearTimeout(release);
    probe = undefined;
    release = undefined;
    damped = false;
  };
  const undamp = () => {
    if (!damped) return;
    disarm();
    write(true);
  };
  const onOnline = () => {
    disarm();
    write(true);
  };
  const onOffline = () => {
    if (damped) return;
    damped = true;
    probe = setInterval(() => {
      if (global.navigator?.onLine !== false) undamp();
    }, OFFLINE_HINT_PROBE_MS);
    release = setTimeout(undamp, OFFLINE_HINT_RELEASE_MS);
    write(false);
  };
  global.addEventListener("online", onOnline);
  global.addEventListener("offline", onOffline);
  if (global.navigator?.onLine === false) queueMicrotask(onOffline);
  return () => {
    disarm();
    global.removeEventListener?.("online", onOnline);
    global.removeEventListener?.("offline", onOffline);
  };
}
