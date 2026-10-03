import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import { record } from "../lib/record";
import { getTimerTime } from "../lib/time";
import type { Attributes } from "../runtime/trace";

interface SyncAccessHandle {
  close(): void;
  flush(): void;
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
}

interface FileHandle {
  createSyncAccessHandle(options?: { mode: "readwrite" }): Promise<SyncAccessHandle>;
}

export interface DirectoryHandle {
  getFileHandle(path: string, options: { create: boolean }): Promise<FileHandle>;
  removeEntry?(path: string): Promise<void>;
}

declare const navigator:
  | undefined
  | {
      storage?: {
        getDirectory?: () => Promise<DirectoryHandle>;
        persist?: () => Promise<boolean>;
      };
    };

declare const DedicatedWorkerGlobalScope: undefined | (new () => unknown);
declare const self: unknown;

const ACCESS_HANDLE_RETRY_BASE_MS = 10;
const ACCESS_HANDLE_RETRY_MAX_MS = 250;
const ACCESS_HANDLE_RETRY_BUDGET_MS = 5_000;
/**
 * Every file either store artifact keeps beside its storage path: the SQL database's log and
 * shared memory, or the log-structured engine's pool. A reset removes all of them, whichever
 * artifact wrote them.
 */
const STORE_SUFFIXES = [
  "",
  "-wal",
  "-shm",
  ...Array.from({ length: 47 }, (_, at) => `-${at + 1}`),
] as const;

/** A worker open phase as the artifact and store instance report them; `degraded` carries its kind. */
export type OpfsDebug = (phase: string, attributes?: Attributes) => void;
export type OpfsRoot = () => Promise<DirectoryHandle>;

const RETRYABLE_ACCESS_HANDLE: ReadonlySet<string | undefined> = new Set([
  "InvalidStateError",
  "NoModificationAllowedError",
  "UnknownError",
]);

/**
 * The origin-private file system as this package reaches it. The page asks it to persist and to
 * delete a database's files; the worker opens the same root and keeps every opened file's
 * exclusive sync access handle here under the numeric handle the WASM imports address it by.
 * Acquisition retries within one budget per root, because a predecessor worker releases its
 * handles asynchronously. Once the root has answered, a file's failure is contention or a
 * transient fault (WebKit's `UnknownError` names "an unknown transient reason"), never a context
 * without OPFS; escaping as one, it would open an empty temporary store in place of the durable
 * one the root holds.
 */
export class Opfs {
  private nextHandle = 0;
  private readonly byHandle = new Map<number, SyncAccessHandle>();
  private readonly byPath = new Map<string, { handle: number; sync: SyncAccessHandle }>();
  private deadline: number | undefined;

  constructor(
    /** Where a degraded acquisition is reported; the runtime that takes this root sets it. */
    public debug?: OpfsDebug,
    private readonly root: OpfsRoot = navigatorRoot,
  ) {}

  /** Asks the browser to keep this origin's storage; the answer gates nothing. */
  persist(): void {
    if (typeof navigator === "undefined" || typeof navigator.storage?.persist !== "function")
      return;
    void navigator.storage.persist().catch(() => undefined);
  }

  /** Removes a database's files without opening them, so a page can reset what a worker owns. */
  async delete(path: string): Promise<void> {
    const directory = await this.root();
    const removeEntry = directory.removeEntry;
    if (removeEntry === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_STORAGE",
        "ConvexEmbeddedClient browser storage requires OPFS removeEntry support.",
      );
    }
    await Promise.all(
      STORE_SUFFIXES.map(async (suffix) => {
        try {
          await removeEntry.call(directory, `${path}${suffix}`);
        } catch (error) {
          if (errorName(error) !== "NotFoundError") throw error;
        }
      }),
    );
  }

  async open(path: string): Promise<SyncAccessHandle> {
    const opened = this.byPath.get(path);
    if (opened !== undefined) return opened.sync;
    return this.hold(path, await this.sync(path));
  }

  /**
   * Opens every file the artifact's store keeps beside `path`, or holds none of them. The files
   * are acquired at once and numbered in `suffixes` order once every one is held.
   */
  async database(path: string, suffixes: readonly string[]): Promise<void> {
    const paths = suffixes.map((suffix) => `${path}${suffix}`).filter((at) => !this.byPath.has(at));
    const acquired = await Promise.allSettled(
      paths.map(async (at) => ({ path: at, sync: await this.sync(at) })),
    );
    const failure = acquired.find((result) => result.status === "rejected");
    if (failure !== undefined) {
      for (const result of acquired) {
        if (result.status === "fulfilled") closeQuietly(result.value.sync);
      }
      this.close();
      throw failure.reason;
    }
    for (const result of acquired) {
      if (result.status === "fulfilled") this.hold(result.value.path, result.value.sync);
    }
  }

  file(path: string): SyncAccessHandle | undefined {
    return this.byPath.get(path)?.sync;
  }

  close(): void {
    for (const sync of this.byHandle.values()) closeQuietly(sync);
    this.byPath.clear();
    this.byHandle.clear();
    this.deadline = undefined;
  }

  /** The `env` imports the WASM store reaches this root through; a failed call answers -1. */
  imports(memory: { buffer: ArrayBufferLike }): Record<string, unknown> {
    const path = (ptr: number, len: number) => getString(memory, ptr, len);
    const bytes = (ptr: number, len: number) => getBytes(memory, ptr, len);
    return {
      opfs_is_dedicated_worker: dedicatedWorker,
      opfs_get_file: guarded(
        (ptr: number, len: number) => this.byPath.get(path(ptr, len))?.handle ?? -404,
      ),
      opfs_close_file: guarded((handle: number) => this.release(handle)),
      opfs_read: guarded((handle: number, ptr: number, len: number, offset: number) =>
        this.held(handle).read(bytes(ptr, len), { at: offset }),
      ),
      opfs_write: guarded((handle: number, ptr: number, len: number, offset: number) =>
        this.held(handle).write(bytes(ptr, len), { at: offset }),
      ),
      opfs_sync: guarded((handle: number) => {
        this.held(handle).flush();
        return 0;
      }),
      opfs_truncate: guarded((handle: number, len: number) => {
        this.held(handle).truncate(len);
        return 0;
      }),
      opfs_remove_file: guarded((ptr: number, len: number) => this.remove(path(ptr, len))),
      opfs_size: guarded((handle: number) => this.held(handle).getSize()),
    };
  }

  /** The same imports for a thread that owns no files: every call answers failure. */
  static stub(): Record<string, unknown> {
    return {
      opfs_is_dedicated_worker: () => false,
      opfs_get_file: () => -1,
      opfs_close_file: () => -1,
      opfs_read: () => -1,
      opfs_write: () => -1,
      opfs_sync: () => -1,
      opfs_truncate: () => -1,
      opfs_remove_file: () => -1,
      opfs_size: () => -1,
    };
  }

  private async sync(path: string): Promise<SyncAccessHandle> {
    const root = await this.root();
    this.deadline ??= getTimerTime() + ACCESS_HANDLE_RETRY_BUDGET_MS;
    return await this.acquire(root, path, this.deadline);
  }

  private hold(path: string, sync: SyncAccessHandle): SyncAccessHandle {
    this.nextHandle += 1;
    this.byPath.set(path, { handle: this.nextHandle, sync });
    this.byHandle.set(this.nextHandle, sync);
    return sync;
  }

  private release(handle: number): number {
    const sync = this.byHandle.get(handle);
    if (sync === undefined) return 0;
    this.byHandle.delete(handle);
    for (const [path, held] of this.byPath) {
      if (held.handle === handle) {
        this.byPath.delete(path);
        break;
      }
    }
    sync.close();
    return 0;
  }

  private remove(path: string): number {
    const sync = this.byPath.get(path)?.sync;
    if (sync !== undefined) {
      sync.truncate(0);
      sync.flush();
    }
    return 0;
  }

  private held(handle: number): SyncAccessHandle {
    const sync = this.byHandle.get(handle);
    if (sync === undefined) throw new EmbeddedInvariantError(`unknown OPFS file handle: ${handle}`);
    return sync;
  }

  private async acquire(
    root: DirectoryHandle,
    path: string,
    deadline: number,
  ): Promise<SyncAccessHandle> {
    const startedAt = getTimerTime();
    for (let attempt = 0; ; attempt += 1) {
      try {
        const sync = await exclusive(await fileHandle(root, path));
        if (attempt > 0) {
          this.debug?.("degraded", {
            kind: "opfs-acquire-reclaimed",
            attempt,
            waited_ms: getTimerTime() - startedAt,
          });
        }
        return sync;
      } catch (error) {
        if (!RETRYABLE_ACCESS_HANDLE.has(errorName(error))) throw error;
        if (getTimerTime() >= deadline) {
          throw new EmbeddedError(
            "EMBEDDED_STORAGE",
            "ConvexEmbeddedClient browser storage could not acquire OPFS. Close or reload other contexts using this embedded database, then try again.",
            { cause: error },
          );
        }
        const delay = Math.min(
          Math.max(0, deadline - getTimerTime()),
          ACCESS_HANDLE_RETRY_MAX_MS,
          ACCESS_HANDLE_RETRY_BASE_MS * 2 ** attempt,
        );
        this.debug?.("degraded", {
          kind: "opfs-acquire-retry",
          attempt,
          waited_ms: getTimerTime() - startedAt,
        });
        await new Promise((resolve) => setTimeout(resolve, delay));
      }
    }
  }
}

async function navigatorRoot(): Promise<DirectoryHandle> {
  if (typeof navigator === "undefined" || typeof navigator.storage?.getDirectory !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory.",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (cause) {
    if (errorName(cause) !== "UnknownError") throw cause;
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "ConvexEmbeddedClient browser storage is unavailable in this browsing context. Open the site in a context that provides OPFS, then reload and try again.",
      { cause },
    );
  }
}

async function fileHandle(root: DirectoryHandle, path: string): Promise<FileHandle> {
  const file = await root.getFileHandle(path, { create: true });
  if (typeof file.createSyncAccessHandle !== "function") {
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "ConvexEmbeddedClient browser storage requires OPFS createSyncAccessHandle support.",
    );
  }
  return file;
}

/** A readwrite handle where the browser offers the mode, else the browser's default. */
async function exclusive(file: FileHandle): Promise<SyncAccessHandle> {
  try {
    return await file.createSyncAccessHandle({ mode: "readwrite" });
  } catch (error) {
    if (RETRYABLE_ACCESS_HANDLE.has(errorName(error))) throw error;
    return file.createSyncAccessHandle();
  }
}

function closeQuietly(sync: SyncAccessHandle): void {
  try {
    sync.close();
  } catch {}
}

function guarded<A extends number[]>(call: (...args: A) => number): (...args: A) => number {
  return (...args) => {
    try {
      return call(...args);
    } catch {
      return -1;
    }
  };
}

function errorName(error: unknown): string | undefined {
  const name = record(error)?.name;
  return typeof name === "string" && name.length > 0 ? name : undefined;
}

function getBytes(memory: { buffer: ArrayBufferLike }, ptr: number, len: number): Uint8Array {
  const offset = ptr >>> 0;
  return new Uint8Array(memory.buffer).subarray(offset, offset + len);
}

function getString(memory: { buffer: ArrayBufferLike }, ptr: number, len: number): string {
  const shared = getBytes(memory, ptr, len);
  const copy = new Uint8Array(shared.length);
  copy.set(shared);
  return new TextDecoder("utf-8").decode(copy);
}

function dedicatedWorker(): boolean {
  return (
    typeof DedicatedWorkerGlobalScope !== "undefined" && self instanceof DedicatedWorkerGlobalScope
  );
}
