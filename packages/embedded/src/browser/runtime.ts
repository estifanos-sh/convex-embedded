import type { ConvexModules } from "../runtime/client";
import { failed, type ConnectionFrame } from "../runtime/connection";
import { Trace, type Attributes } from "../runtime/trace";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { errorMessage } from "../lib/error";
import { Setup } from "../storage/setup";
import {
  LocalRunner,
  type LocalModuleMap,
  type Runner,
  type RuntimeFunctionManifest,
} from "../runtime/runner";
import type { StoreSchema } from "../storage/types";
import { getTimerTime } from "../lib/time";
import { number, record, text } from "../lib/record";
import { WasmArtifact, type PthreadRegistry, type WasmSource } from "./artifact";
import type { StoreRecovery } from "./recovery";
import { Opfs } from "./opfs";
import { Store } from "../storage/store";
import { WasmStore } from "./store";
import { Debug } from "./debug";
import { Page, type WorkerPage } from "./page";
import { WorkerRemote } from "./remote";

export interface WorkerOptions {
  debug?: Debug;
  localModules?: LocalModuleMap;
  modules: ConvexModules;
  manifest?: RuntimeFunctionManifest;
  moduleGraphHash?: string;
  page?: WorkerPage;
  setup?: { graphHash: string; reference: string };
  remote?: boolean;
  storageWaitNoticeMs?: number;
  storagePath: string;
  temporaryStoragePath?: string;
  storeSchema: StoreSchema;
  wasm?: WasmSource;
}

const STORAGE_WAIT_NOTICE_MS = 3_000;

const OPEN_EVENT_BY_DEBUG: Record<string, string> = {
  "worker:opfs:register:start": "opfs-register",
  "worker:wasm:load:start": "wasm-load",
  "worker:store:open:start": "store-open",
  "worker:store:setup:start": "store-setup",
  "worker:store:wal-write:start": "store-wal-write",
};

/** The open span's event for a debug phase, or `undefined` when the phase is not a milestone. */
function openEvent(
  phase: string,
  detail: unknown,
): { name: string; attributes?: Attributes } | undefined {
  const named = OPEN_EVENT_BY_DEBUG[phase];
  if (named) return { name: named };
  const fields = record(detail) ?? {};
  if (phase === "worker:opfs:acquire:retry" || phase === "worker:opfs:acquire:reclaimed") {
    return {
      name: "degraded",
      attributes: {
        kind:
          phase === "worker:opfs:acquire:retry" ? "opfs-acquire-retry" : "opfs-acquire-reclaimed",
        attempt: number(fields.attempt),
        waited_ms: number(fields.waitedMs),
      },
    };
  }
  if (phase === "worker:storage:temporary") {
    return {
      name: "degraded",
      attributes: { kind: "temporary-storage", error: text(fields.error) },
    };
  }
  return undefined;
}

const STARTING: ConnectionFrame = { local: { status: "starting" } };

/**
 * The worker's runtime over one opened store: its runner, its trace, its page slot, and its
 * remote. `open` runs the store instance and candidate setup, reporting each milestone on the
 * `runtime.open` span and the page's local connection state. `abandoned` is a store instance the
 * recovery gave up on: its threads are gone, so closing skips the store.
 */
export class Worker {
  state: "open" | "abandoned" | "closed" = "open";
  /** The leader term that fences every replication frame this runtime produces. */
  term?: { leader: string; incarnation: string };
  recovery?: StoreRecovery;
  readonly stops = new Map<number, () => void>();
  readonly remote: WorkerRemote;

  constructor(
    readonly trace: Trace,
    readonly page: Page,
    readonly debug: Debug,
    readonly opfs: Opfs,
    readonly runner: Runner,
    readonly store: Store<WasmStore>,
    readonly pthreads?: PthreadRegistry,
  ) {
    this.remote = new WorkerRemote(this);
  }

  static async open(options: WorkerOptions): Promise<Worker> {
    const debug = options.debug ?? new Debug();
    const page = new Page(options.page);
    const trace = new Trace("worker", page);
    const opening = trace.open("runtime.open", { runner: "worker", persistence: "durable" });
    let persistence: "durable" | "temporary" = "durable";
    let worker: Worker | undefined;
    const progress = (event: { name: string; attributes?: Attributes }): void => {
      opening.event(event.name, event.attributes);
      page.frame(STARTING);
    };
    const phase = new Debug(({ phase, detail }) => {
      debug.write(phase, detail);
      if (phase === "worker:wasm:thread:error" || phase === "worker:wasm:thread:messageerror") {
        worker?.recovery?.reportThreadError(0);
        const message = text(record(detail)?.message) ?? "embedded storage worker thread crashed";
        page.frame(failed(message));
        return;
      }
      const event = openEvent(phase, detail);
      if (event === undefined) return;
      if (phase === "worker:storage:temporary") {
        persistence = "temporary";
        opening.set({ persistence });
      }
      progress(event);
    });
    const openStartedAt = getTimerTime();
    const slowOpenTimer = setTimeout(() => {
      progress({
        name: "degraded",
        attributes: { kind: "slow-open", waited_ms: getTimerTime() - openStartedAt },
      });
    }, options.storageWaitNoticeMs ?? STORAGE_WAIT_NOTICE_MS);
    const opfs = new Opfs((name, detail) => phase.write(name, detail));
    let store: Store<WasmStore> | undefined;
    let pthreads: PthreadRegistry | undefined;
    try {
      let storagePath = options.storagePath;
      if (!storagePath.startsWith(":memory:")) {
        phase.write("worker:opfs:register:start");
        try {
          await opfs.directory.database(storagePath);
          phase.write("worker:opfs:register:done");
        } catch (error) {
          if (options.temporaryStoragePath === undefined || storageFault(error) !== "unavailable") {
            throw error;
          }
          storagePath = options.temporaryStoragePath;
          phase.write("worker:storage:temporary", { error: errorMessage(error) });
        }
      }
      phase.write("worker:wasm:load:start");
      const wasm = await WasmArtifact.open(options.wasm, {
        debug: (name, detail) => phase.write(name, detail),
        opfs: opfs.directory,
      });
      pthreads = wasm.pthreads;
      phase.write("worker:wasm:load:done");
      phase.write("worker:store:open:start");
      const opened = new Store(
        await WasmStore.open(
          wasm.module.Store,
          storagePath,
          storagePath,
          EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        ),
      );
      store = opened;
      phase.write("worker:store:open:done");
      try {
        phase.write("worker:store:wal-write:start");
        await opened.wal.write();
        phase.write("worker:store:wal-write:done");
      } catch (error) {
        phase.error("worker:store:wal-write:error", error);
      }
      progress({ name: "store-setup" });
      const setup = options.setup;
      if (setup !== undefined && setup.graphHash !== options.moduleGraphHash) {
        throw new Error("Candidate setup graph identity does not match the worker runtime.");
      }
      const runner = await new Setup<Runner>(store, {
        runner: async ({ schema: runnerSchema, mode, remote }) => {
          const candidateRunner = new LocalRunner(options.modules, opened, runnerSchema, {
            deferNotify: (run: () => void) => {
              setTimeout(run, 0);
            },
            localModules: options.localModules,
            moduleGraphHash: options.moduleGraphHash,
            manifest: options.manifest,
            mode,
            remote,
            trace,
          });
          await candidateRunner.local.ready;
          return candidateRunner;
        },
        progress: () => progress({ name: "store-setup" }),
        remote: options.remote === true,
        schema: options.storeSchema,
        action:
          setup &&
          (async (setupRunner) => {
            await setupRunner.action(setup.reference, {}, { allowInternal: true, auth: null });
          }),
      }).open();
      clearTimeout(slowOpenTimer);
      opening.event("ready");
      trace.close(opening);
      page.frame({ local: { persistence, status: "ready" } });
      worker = new Worker(trace, page, debug, opfs, runner, opened, pthreads);
      return worker;
    } catch (error) {
      clearTimeout(slowOpenTimer);
      opening.event("degraded", {
        kind: storageFault(error) === "corrupt" ? "corrupt" : "failed",
        error: errorMessage(error),
      });
      trace.close(opening, error);
      page.frame(failed(error));
      await store?.close().catch(() => undefined);
      opfs.close();
      throw error;
    }
  }

  get closed(): boolean {
    return this.state === "closed";
  }

  get abandoned(): boolean {
    return this.state === "abandoned";
  }

  /** Marks the store instance dead: nothing is awaited on it again, and `close` skips it. */
  abandon(): void {
    if (this.state === "open") this.state = "abandoned";
  }

  async close(): Promise<void> {
    const abandoned = this.abandoned;
    this.state = "closed";
    this.recovery?.close();
    await this.remote.close(!abandoned);
    for (const stop of this.stops.values()) stop();
    this.stops.clear();
    try {
      if (!abandoned) await this.store.close();
    } finally {
      this.pthreads?.close();
      this.opfs.close();
    }
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }
}

const UNAVAILABLE_STORAGE_NAMES = new Set([
  "InvalidStateError",
  "NotAllowedError",
  "NotSupportedError",
  "QuotaExceededError",
  "SecurityError",
  "UnknownError",
]);

/**
 * What a storage open failure says about the store: `unavailable` means this browsing context
 * cannot provide OPFS at all, so a temporary store may stand in; `corrupt` means the file exists
 * but is not a database. Live-owner contention is neither.
 */
export function storageFault(error: unknown): "unavailable" | "corrupt" | undefined {
  const name = text(record(error)?.name);
  const message = errorMessage(error);
  if (
    (name !== undefined && UNAVAILABLE_STORAGE_NAMES.has(name)) ||
    message.includes("requires navigator.storage.getDirectory") ||
    message.includes("storage is unavailable in this browsing context") ||
    message.includes("requires OPFS createSyncAccessHandle support")
  ) {
    return "unavailable";
  }
  if (message.includes("Corrupt database") || message.includes("File is not a database")) {
    return "corrupt";
  }
  return undefined;
}
