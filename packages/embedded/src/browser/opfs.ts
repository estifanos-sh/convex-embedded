import { getTimerTime } from "../lib/time";

type SyncAccessHandle = {
  close(): void;
  flush(): void;
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
};

type DirectoryHandle = {
  getFileHandle(
    path: string,
    options: { create: boolean },
  ): Promise<{
    createSyncAccessHandle(options?: { mode: "readwrite" }): Promise<SyncAccessHandle>;
  }>;
  removeEntry?(path: string): Promise<void>;
};

declare const navigator:
  | undefined
  | {
      storage?: {
        getDirectory?: () => Promise<DirectoryHandle>;
        persist?: () => Promise<boolean>;
        persisted?: () => Promise<boolean>;
      };
    };

declare const DedicatedWorkerGlobalScope: undefined | (new () => unknown);
declare const self: unknown;

const ACCESS_HANDLE_RETRY_BASE_MS = 10;
const ACCESS_HANDLE_RETRY_MAX_MS = 250;
export const OPFS_ACCESS_HANDLE_RETRY_BUDGET_MS = 5_000;

type OpfsDebug = (phase: string, detail?: unknown) => void;
type OpfsRoot = () => Promise<DirectoryHandle>;

export class OpfsDirectory {
  private nextHandle = 0;
  private readonly byHandle = new Map<number, SyncAccessHandle>();
  private readonly byPath = new Map<string, { handle: number; sync: SyncAccessHandle }>();
  private accessHandleDeadline: number | undefined;

  constructor(
    private readonly debug?: OpfsDebug,
    private readonly root: OpfsRoot = opfsRoot,
  ) {}

  async registerFile(path: string): Promise<void> {
    if (this.byPath.has(path)) return;
    const root = await this.root();
    const file = await root.getFileHandle(path, { create: true });
    if (typeof file.createSyncAccessHandle !== "function") {
      throw new Error(
        "ConvexEmbeddedClient browser storage requires OPFS createSyncAccessHandle support.",
      );
    }
    this.accessHandleDeadline ??= now() + OPFS_ACCESS_HANDLE_RETRY_BUDGET_MS;
    const sync = await createSyncAccessHandleWithRetry(file, this.accessHandleDeadline, this.debug);
    this.nextHandle += 1;
    this.byPath.set(path, { handle: this.nextHandle, sync });
    this.byHandle.set(this.nextHandle, sync);
  }

  closeFile(handle: number): number {
    const sync = this.byHandle.get(handle);
    this.debug?.("worker:opfs:close-file", { handle, registered: sync !== undefined });
    if (!sync) return 0;
    this.byHandle.delete(handle);
    for (const [path, file] of this.byPath) {
      if (file.handle === handle) {
        this.byPath.delete(path);
        break;
      }
    }
    sync.close();
    return 0;
  }

  removeFile(path: string): number {
    const file = this.byPath.get(path);
    this.debug?.("worker:opfs:remove-file", { path, registered: file !== undefined });
    if (file) {
      file.sync.truncate(0);
      file.sync.flush();
    }
    return 0;
  }

  closeAll(): void {
    for (const file of this.byPath.values()) {
      try {
        file.sync.close();
      } catch {}
    }
    this.byPath.clear();
    this.byHandle.clear();
    this.accessHandleDeadline = undefined;
  }

  getFileHandle(path: string): number | null {
    return this.byPath.get(path)?.handle ?? null;
  }

  read(handle: number, buffer: Uint8Array, offset: number): number {
    return this.file(handle).read(buffer, { at: Number(offset) });
  }

  write(handle: number, buffer: Uint8Array, offset: number): number {
    return this.file(handle).write(buffer, { at: Number(offset) });
  }

  sync(handle: number): number {
    this.file(handle).flush();
    return 0;
  }

  truncate(handle: number, size: number): number {
    this.debug?.("worker:opfs:truncate", { handle, size });
    this.file(handle).truncate(size);
    return 0;
  }

  size(handle: number): number {
    return this.file(handle).getSize();
  }

  private file(handle: number): SyncAccessHandle {
    const file = this.byHandle.get(handle);
    if (!file) throw new Error(`unknown OPFS file handle: ${handle}`);
    return file;
  }
}

export function requestStoragePersistence(debug?: OpfsDebug): void {
  if (typeof navigator === "undefined" || typeof navigator.storage?.persist !== "function") return;
  void navigator.storage
    .persist()
    .then((granted) => debug?.("worker:opfs:persist", { granted }))
    .catch(() => undefined);
}

async function opfsRoot(): Promise<DirectoryHandle> {
  if (typeof navigator === "undefined" || typeof navigator.storage?.getDirectory !== "function") {
    throw new Error(
      "ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory.",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (cause) {
    if (!isUnknownError(cause)) throw cause;
    throw Object.assign(
      new Error(
        "ConvexEmbeddedClient browser storage is unavailable in this browsing context. Open the site in a context that provides OPFS, then reload and try again.",
      ),
      { cause },
    );
  }
}

async function createSyncAccessHandleWithRetry(
  file: {
    createSyncAccessHandle(options?: { mode: "readwrite" }): Promise<SyncAccessHandle>;
  },
  deadline: number,
  debug?: OpfsDebug,
): Promise<SyncAccessHandle> {
  const startedAt = now();
  for (let attempt = 0; ; attempt += 1) {
    try {
      const sync = await openExclusiveSyncAccessHandle(file);
      if (attempt > 0) {
        debug?.("worker:opfs:acquire:reclaimed", { attempt, waitedMs: now() - startedAt });
      }
      return sync;
    } catch (error) {
      if (!isRetryableAccessHandleError(error)) throw error;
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
      debug?.("worker:opfs:acquire:retry", {
        attempt,
        delayMs: delay,
        error: errorName(error),
        waitedMs,
      });
      await sleep(delay);
    }
  }
}

async function openExclusiveSyncAccessHandle(file: {
  createSyncAccessHandle(options?: { mode: "readwrite" }): Promise<SyncAccessHandle>;
}): Promise<SyncAccessHandle> {
  try {
    return await file.createSyncAccessHandle({ mode: "readwrite" });
  } catch (error) {
    if (isRetryableAccessHandleError(error)) throw error;
    return file.createSyncAccessHandle();
  }
}

function now(): number {
  return getTimerTime();
}

function isRetryableAccessHandleError(error: unknown): boolean {
  const name = errorName(error);
  return name === "NoModificationAllowedError" || name === "UnknownError";
}

function isUnknownError(error: unknown): boolean {
  return errorName(error) === "UnknownError";
}

function errorName(error: unknown): string | undefined {
  if (typeof error !== "object" || error === null) return undefined;
  const name = (error as { name?: unknown }).name;
  return typeof name === "string" && name.length > 0 ? name : undefined;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function registerTursoFiles(opfs: OpfsDirectory, path: string): Promise<void> {
  try {
    await opfs.registerFile(path);
    await opfs.registerFile(`${path}-wal`);
    await opfs.registerFile(`${path}-shm`);
  } catch (error) {
    opfs.closeAll();
    throw error;
  }
}

/** @internal */
export async function resetTursoFiles(opfs: OpfsDirectory, path: string): Promise<void> {
  opfs.closeAll();
  await registerTursoFiles(opfs, path);
  for (const suffix of ["", "-wal", "-shm"]) {
    opfs.removeFile(`${path}${suffix}`);
  }
}

/** @internal */
export async function resetBrowserTursoFiles(
  path: string,
  root: OpfsRoot = opfsRoot,
): Promise<void> {
  const directory = await root();
  const removeEntry = directory.removeEntry;
  if (removeEntry === undefined) {
    throw new Error("ConvexEmbeddedClient browser storage requires OPFS removeEntry support.");
  }
  await Promise.all(
    ["", "-wal", "-shm"].map(async (suffix) => {
      try {
        await removeEntry.call(directory, `${path}${suffix}`);
      } catch (error) {
        if (errorName(error) !== "NotFoundError") throw error;
      }
    }),
  );
}

export function opfsImports(
  opfs: OpfsDirectory,
  memory: { buffer: ArrayBufferLike },
): Record<string, unknown> {
  return {
    opfs_is_dedicated_worker: isDedicatedWorker,
    opfs_get_file(ptr: number, len: number): number {
      try {
        return opfs.getFileHandle(getString(memory, ptr, len)) ?? -404;
      } catch {
        return -1;
      }
    },
    opfs_close_file(handle: number): number {
      try {
        return opfs.closeFile(handle);
      } catch {
        return -1;
      }
    },
    opfs_read(handle: number, ptr: number, len: number, offset: number): number {
      try {
        return opfs.read(handle, getBytes(memory, ptr, len), offset);
      } catch {
        return -1;
      }
    },
    opfs_write(handle: number, ptr: number, len: number, offset: number): number {
      try {
        return opfs.write(handle, getBytes(memory, ptr, len), offset);
      } catch {
        return -1;
      }
    },
    opfs_sync(handle: number): number {
      try {
        return opfs.sync(handle);
      } catch {
        return -1;
      }
    },
    opfs_truncate(handle: number, len: number): number {
      try {
        return opfs.truncate(handle, len);
      } catch {
        return -1;
      }
    },
    opfs_remove_file(ptr: number, len: number): number {
      try {
        return opfs.removeFile(getString(memory, ptr, len));
      } catch {
        return -1;
      }
    },
    opfs_size(handle: number): number {
      try {
        return opfs.size(handle);
      } catch {
        return -1;
      }
    },
  };
}

export function opfsStubImports(): Record<string, unknown> {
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

function isDedicatedWorker(): boolean {
  return (
    typeof DedicatedWorkerGlobalScope !== "undefined" && self instanceof DedicatedWorkerGlobalScope
  );
}
