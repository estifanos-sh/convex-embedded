import { record } from "../lib/record";
import { getTimerTime } from "../lib/time";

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
const DATABASE_SUFFIXES = ["", "-wal", "-shm"] as const;

export type OpfsDebug = (phase: string, detail?: unknown) => void;
export type OpfsRoot = () => Promise<DirectoryHandle>;

const RETRYABLE_ACCESS_HANDLE: ReadonlySet<string | undefined> = new Set([
  "NoModificationAllowedError",
  "UnknownError",
]);

/**
 * The origin-private file system as this package reaches it. The page asks it to persist and to
 * delete a database's files; the worker opens the same root as `directory`, the one place sync
 * access handles live.
 */
export class Opfs {
  readonly directory: OpfsDirectory;

  constructor(
    private readonly debug?: OpfsDebug,
    private readonly root: OpfsRoot = navigatorRoot,
  ) {
    this.directory = new OpfsDirectory(root, debug);
  }

  /** Asks the browser to keep this origin's storage; the answer gates nothing. */
  persist(): void {
    if (typeof navigator === "undefined" || typeof navigator.storage?.persist !== "function")
      return;
    void navigator.storage
      .persist()
      .then((granted) => this.debug?.("worker:opfs:persist", { granted }))
      .catch(() => undefined);
  }

  /** Removes a database's files without opening them, so a page can reset what a worker owns. */
  async delete(path: string): Promise<void> {
    const directory = await this.root();
    const removeEntry = directory.removeEntry;
    if (removeEntry === undefined) {
      throw new Error("ConvexEmbeddedClient browser storage requires OPFS removeEntry support.");
    }
    await Promise.all(
      DATABASE_SUFFIXES.map(async (suffix) => {
        try {
          await removeEntry.call(directory, `${path}${suffix}`);
        } catch (error) {
          if (errorName(error) !== "NotFoundError") throw error;
        }
      }),
    );
  }

  close(): void {
    this.directory.close();
  }
}

/** One file held open through an exclusive sync access handle. */
export class OpfsFile {
  constructor(
    readonly handle: number,
    private readonly sync: SyncAccessHandle,
  ) {}

  get size(): number {
    return this.sync.getSize();
  }

  read(buffer: Uint8Array, at: number): number {
    return this.sync.read(buffer, { at: Number(at) });
  }

  write(buffer: Uint8Array, at: number): number {
    return this.sync.write(buffer, { at: Number(at) });
  }

  flush(): void {
    this.sync.flush();
  }

  truncate(size: number): void {
    this.sync.truncate(size);
  }

  close(): void {
    this.sync.close();
  }
}

/**
 * The root directory as the worker holds it: every opened file keeps its exclusive sync access
 * handle here under the numeric handle the WASM imports address it by. Acquisition retries within
 * one budget per directory, because a predecessor worker releases its handles asynchronously.
 */
export class OpfsDirectory {
  private nextHandle = 0;
  private readonly byHandle = new Map<number, OpfsFile>();
  private readonly byPath = new Map<string, OpfsFile>();
  private deadline: number | undefined;

  constructor(
    private readonly root: OpfsRoot = navigatorRoot,
    private readonly debug?: OpfsDebug,
  ) {}

  async open(path: string): Promise<OpfsFile> {
    const opened = this.byPath.get(path);
    if (opened !== undefined) return opened;
    const root = await this.root();
    const file = await root.getFileHandle(path, { create: true });
    if (typeof file.createSyncAccessHandle !== "function") {
      throw new Error(
        "ConvexEmbeddedClient browser storage requires OPFS createSyncAccessHandle support.",
      );
    }
    this.deadline ??= now() + ACCESS_HANDLE_RETRY_BUDGET_MS;
    const sync = await this.acquire(file, this.deadline);
    this.nextHandle += 1;
    const held = new OpfsFile(this.nextHandle, sync);
    this.byPath.set(path, held);
    this.byHandle.set(held.handle, held);
    return held;
  }

  /** Opens a database with its write-ahead log and shared memory, or holds none of them. */
  async database(path: string): Promise<void> {
    try {
      for (const suffix of DATABASE_SUFFIXES) await this.open(`${path}${suffix}`);
    } catch (error) {
      this.close();
      throw error;
    }
  }

  file(path: string): OpfsFile | undefined {
    return this.byPath.get(path);
  }

  close(): void {
    for (const file of this.byPath.values()) {
      try {
        file.close();
      } catch {}
    }
    this.byPath.clear();
    this.byHandle.clear();
    this.deadline = undefined;
  }

  /** The `env` imports the WASM store reaches this directory through; a failed call answers -1. */
  imports(memory: { buffer: ArrayBufferLike }): Record<string, unknown> {
    const path = (ptr: number, len: number) => getString(memory, ptr, len);
    const bytes = (ptr: number, len: number) => getBytes(memory, ptr, len);
    return {
      opfs_is_dedicated_worker: dedicatedWorker,
      opfs_get_file: guarded(
        (ptr: number, len: number) => this.file(path(ptr, len))?.handle ?? -404,
      ),
      opfs_close_file: guarded((handle: number) => this.release(handle)),
      opfs_read: guarded((handle: number, ptr: number, len: number, offset: number) =>
        this.held(handle).read(bytes(ptr, len), offset),
      ),
      opfs_write: guarded((handle: number, ptr: number, len: number, offset: number) =>
        this.held(handle).write(bytes(ptr, len), offset),
      ),
      opfs_sync: guarded((handle: number) => {
        this.held(handle).flush();
        return 0;
      }),
      opfs_truncate: guarded((handle: number, len: number) => {
        this.debug?.("worker:opfs:truncate", { handle, size: len });
        this.held(handle).truncate(len);
        return 0;
      }),
      opfs_remove_file: guarded((ptr: number, len: number) => this.remove(path(ptr, len))),
      opfs_size: guarded((handle: number) => this.held(handle).size),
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

  private release(handle: number): number {
    const file = this.byHandle.get(handle);
    this.debug?.("worker:opfs:close-file", { handle, registered: file !== undefined });
    if (file === undefined) return 0;
    this.byHandle.delete(handle);
    for (const [path, held] of this.byPath) {
      if (held === file) {
        this.byPath.delete(path);
        break;
      }
    }
    file.close();
    return 0;
  }

  private remove(path: string): number {
    const file = this.byPath.get(path);
    this.debug?.("worker:opfs:remove-file", { path, registered: file !== undefined });
    if (file !== undefined) {
      file.truncate(0);
      file.flush();
    }
    return 0;
  }

  private held(handle: number): OpfsFile {
    const file = this.byHandle.get(handle);
    if (file === undefined) throw new Error(`unknown OPFS file handle: ${handle}`);
    return file;
  }

  private async acquire(file: FileHandle, deadline: number): Promise<SyncAccessHandle> {
    const startedAt = now();
    for (let attempt = 0; ; attempt += 1) {
      try {
        const sync = await exclusive(file);
        if (attempt > 0) {
          this.debug?.("worker:opfs:acquire:reclaimed", { attempt, waitedMs: now() - startedAt });
        }
        return sync;
      } catch (error) {
        if (!RETRYABLE_ACCESS_HANDLE.has(errorName(error))) throw error;
        const waitedMs = now() - startedAt;
        if (now() >= deadline) {
          throw Object.assign(
            new Error(
              "ConvexEmbeddedClient browser storage could not acquire OPFS. Close or reload other contexts using this embedded database, then try again.",
            ),
            { cause: error },
          );
        }
        const delay = Math.min(
          Math.max(0, deadline - now()),
          ACCESS_HANDLE_RETRY_MAX_MS,
          ACCESS_HANDLE_RETRY_BASE_MS * 2 ** attempt,
        );
        this.debug?.("worker:opfs:acquire:retry", {
          attempt,
          delayMs: delay,
          error: errorName(error),
          waitedMs,
        });
        await sleep(delay);
      }
    }
  }
}

async function navigatorRoot(): Promise<DirectoryHandle> {
  if (typeof navigator === "undefined" || typeof navigator.storage?.getDirectory !== "function") {
    throw new Error(
      "ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory.",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (cause) {
    if (errorName(cause) !== "UnknownError") throw cause;
    throw Object.assign(
      new Error(
        "ConvexEmbeddedClient browser storage is unavailable in this browsing context. Open the site in a context that provides OPFS, then reload and try again.",
      ),
      { cause },
    );
  }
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

function guarded<A extends number[]>(call: (...args: A) => number): (...args: A) => number {
  return (...args) => {
    try {
      return call(...args);
    } catch {
      return -1;
    }
  };
}

function now(): number {
  return getTimerTime();
}

function errorName(error: unknown): string | undefined {
  const name = record(error)?.name;
  return typeof name === "string" && name.length > 0 ? name : undefined;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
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
