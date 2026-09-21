import { EmbeddedAuthState, EmbeddedClient, stamp, type LocalSetupAction } from "../runtime/client";
import { validateLocalSetup } from "../local/internal";
import { createRuntimeIdentity } from "./identity";
import { storageOwnerLockName } from "./coordinator/protocol";
import { requestStoragePersistence, resetBrowserTursoFiles } from "./opfs";
import { BrowserLifecycleRunner, type BrowserRunnerHandle } from "./lifecycle";
import { WorkerRunner, type WorkerRunnerInit } from "./proxy";
import type { EmbeddedWorkerSource, RuntimeIdentity } from "./protocol";
import type { LocalModuleMap } from "../runtime/runner";
import { browserStoragePath } from "./storage";

declare const Worker:
  | undefined
  | (new (url: URL, options: { name?: string; type: "module" }) => EmbeddedWorkerSource);
declare const navigator: { locks?: PageLockManager } | undefined;

export type {
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
  EmbeddedSpan,
  EmbeddedSpanAttributes,
  EmbeddedSpanEvent,
  OpenTelemetry,
  Watch,
} from "../runtime/client";
export type { ConvexEmbeddedSchema } from "../schema/define";

/**
 * Browser client configuration.
 *
 * @remarks Omit `url` for a device-only client; supplying it enables hosted replication.
 * @public
 */
export interface ConvexEmbeddedClientOptions {
  /** Value sent in the Convex-Client request header when hosted replication is enabled. */
  convexClientHeader?: string;
  /** Hosted Convex deployment URL. Omit it to keep all work on this device. */
  url?: string;

  /** @internal */
  readonly __convexEmbeddedClientOptionsBrand?: never;
}

const BROWSER_WORKER_INIT_TIMEOUT_MS = 15_000;
let browserLocalModules: LocalModuleMap | undefined;

/** @internal */
export function setBrowserLocalModules(modules: LocalModuleMap | undefined): void {
  browserLocalModules = modules;
}

/**
 * A browser client backed by the dedicated-worker OPFS runtime.
 *
 * @extends EmbeddedClient
 * @remarks The page realm coordinates lifecycle and exposes the client API while the worker owns
 * durable storage and merge execution.
 * @public
 */
export class ConvexEmbeddedClient extends EmbeddedClient {
  /**
   * Creates a browser client without opening its worker or OPFS store.
   *
   * @param options Browser storage and optional hosted replication settings.
   */
  constructor(options: ConvexEmbeddedClientOptions = {}) {
    const authState = new EmbeddedAuthState();
    let browserSetup: { graphHash: string; reference: string } | undefined;
    const configure = (setup: LocalSetupAction | undefined): void => {
      if (setup === undefined) return;
      const { reference, graphHash } = stamp(setup);
      if (graphHash !== createRuntimeIdentity().moduleGraphHash) {
        throw new Error(
          "Candidate setup does not match the loaded browser module graph. Import it from this application build.",
        );
      }
      browserSetup = { graphHash, reference };
    };
    super({
      authState,
      hosted:
        options.url === undefined
          ? undefined
          : { url: options.url, convexClientHeader: options.convexClientHeader },
      start: async (setup) => {
        configure(setup);
        if (browserSetup !== undefined) {
          await validateLocalSetup(browserSetup, browserLocalModules, "browser");
        }
        dedicatedWorker();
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
        const runtime = new BrowserLifecycleRunner(
          () => defaultBrowserRuntime(options, authState, identity, storagePath, browserSetup),
          { hosted: options.url !== undefined },
        );
        return { close: () => runtime.close(), runner: runtime };
      },
      resetLocalStore: async () => {
        await resetBrowserTursoFiles(browserStoragePath());
      },
    });
  }
}

function defaultBrowserRuntime(
  options: ConvexEmbeddedClientOptions,
  authState: EmbeddedAuthState,
  identity: RuntimeIdentity,
  storagePath: string,
  setup: { graphHash: string; reference: string } | undefined,
): BrowserRunnerHandle {
  const remote =
    options.url === undefined
      ? undefined
      : { url: options.url, convexClientHeader: options.convexClientHeader };
  const runner = ownedBrowserWorker({
    identity,
    remote,
    remoteAuth:
      remote === undefined
        ? undefined
        : async (args) => (await authState.fetchToken?.(args)) ?? null,
    storagePath,
    setup,
  });
  void runner.initialized().catch(() => runner.terminate());
  return {
    close: () => runner.close(),
    closeNow: () => runner.terminate(),
    runner,
  };
}

function ownedBrowserWorker(init: WorkerRunnerInit & { identity: RuntimeIdentity }): WorkerRunner {
  const ownership = createBrowserStorageOwnership(init.identity);
  const runner = new WorkerRunner(defaultRuntimeWorker(), {
    ...init,
    initTimeoutMs: BROWSER_WORKER_INIT_TIMEOUT_MS,
    onDispose: (error) => ownership.close(error),
    storageOwner: ownership.initial,
  });
  ownership.bind(
    () => {
      void runner.storage.owner.write().catch(() => runner.terminate());
    },
    () => runner.terminate(),
  );
  return runner;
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
  close(error?: unknown): void;
}

/** @internal */
export function createBrowserStorageOwnership(
  identity: RuntimeIdentity,
  locks: PageLockManager | undefined = typeof navigator === "undefined"
    ? undefined
    : navigator.locks,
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
    close: (error) => {
      if (closed) return;
      closed = true;
      if (!initialSettled) {
        initialSettled = true;
        rejectInitial(error ?? new Error("ConvexEmbeddedClient browser storage ownership closed."));
      }
      queued.abort();
      release?.();
    },
    initial,
  };
}

function defaultRuntimeWorker(): EmbeddedWorkerSource {
  return new (dedicatedWorker())(new URL("./browser-embedded.mjs", import.meta.url), {
    name: "convex-embedded",
    type: "module",
  });
}

function dedicatedWorker(): Exclude<typeof Worker, undefined> {
  if (typeof Worker === "undefined") {
    throw new Error(
      "ConvexEmbeddedClient browser runtime requires Dedicated Worker support. This browser cannot run @estifanos-sh/convex-embedded/browser.",
    );
  }
  return Worker;
}
