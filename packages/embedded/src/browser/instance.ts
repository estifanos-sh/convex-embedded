import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { errorMessage } from "../lib/error";
import { record, text } from "../lib/record";
import { Store } from "../storage/store";
import { loadWasmModule, PthreadRegistry, type WasmSource } from "./artifact";
import { OpfsDirectory, registerTursoFiles } from "./opfs";
import { Debug } from "./debug";
import { WasmStore } from "./store";

export interface StoreInstanceOptions {
  debug?: Debug;
  storagePath: string;
  temporaryStoragePath?: string;
  wasm?: WasmSource;
}

/** One opened WASM store: its files registered, its threads owned, its WAL written once. */
export class StoreInstance {
  private constructor(
    readonly store: Store<WasmStore>,
    readonly pthreads: PthreadRegistry,
    readonly storagePath: string,
    readonly storageBindingId: string,
  ) {}

  static async open(opfs: OpfsDirectory, options: StoreInstanceOptions): Promise<StoreInstance> {
    const debug = options.debug ?? new Debug();
    const pthreads = new PthreadRegistry();
    let storagePath = options.storagePath;
    if (!storagePath.startsWith(":memory:")) {
      debug.write("worker:opfs:register:start");
      try {
        await registerTursoFiles(opfs, storagePath);
        debug.write("worker:opfs:register:done");
      } catch (error) {
        if (options.temporaryStoragePath === undefined || storageFault(error) !== "unavailable") {
          throw error;
        }
        storagePath = options.temporaryStoragePath;
        debug.write("worker:storage:temporary", { error: errorMessage(error) });
      }
    }
    debug.write("worker:wasm:load:start");
    const wasm = await loadWasmModule(options.wasm, {
      debug: (phase, detail) => debug.write(phase, detail),
      opfs,
      registry: pthreads,
    });
    const storageBindingId = wasm.bindingContractId();
    debug.write("worker:wasm:load:done");
    debug.write("worker:store:open:start");
    const store = new Store(
      await WasmStore.open(
        wasm.Store,
        storagePath,
        storagePath,
        EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      ),
    );
    debug.write("worker:store:open:done");
    try {
      debug.write("worker:store:wal-write:start");
      await store.wal.write();
      debug.write("worker:store:wal-write:done");
    } catch (error) {
      debug.error("worker:store:wal-write:error", error);
    }
    return new StoreInstance(store, pthreads, storagePath, storageBindingId);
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
