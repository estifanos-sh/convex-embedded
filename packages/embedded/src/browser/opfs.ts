import {
  EmbeddedError,
  EmbeddedInvariantError,
  StorageUnavailableError,
  StoreHeldError,
} from "../lib/error";
import { record } from "../lib/record";
import type { Attributes } from "../client/trace";
import type { WasmInstance } from "./instance";
import { Verifier } from "./verifier";
import type { Files } from "../../../../docs/spec/storage/outbox.md";

interface SyncAccessHandle {
  close(): void;
  flush(): void;
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
}

interface FileHandle {
  getFile(): Promise<{ size: number; text(): Promise<string> }>;
  createSyncAccessHandle(options?: { mode: "readwrite" | "read-only" }): Promise<SyncAccessHandle>;
  move?(directory: DirectoryHandle, name: string): Promise<void>;
}

export interface DirectoryHandle {
  getFileHandle(path: string, options: { create: boolean }): Promise<FileHandle>;
  keys(): AsyncIterable<string>;
  removeEntry?(path: string): Promise<void>;
}

declare const navigator:
  | undefined
  | {
      storage?: {
        getDirectory?: () => Promise<DirectoryHandle>;
        persist?: () => Promise<boolean>;
      };
      locks: { request<T>(name: string, work: () => Promise<T>): Promise<T> };
    };

declare const DedicatedWorkerGlobalScope: undefined | (new () => unknown);
declare const self: unknown;

/** The files an installed pack names, one name a line, beside the store that installed it. */
const PACK_SUFFIX = ".pack";

/**
 * The files the store keeps beside its storage path, which the worker opens before it
 * instantiates the module: the engine's pool of manifest, both logs, a fold's segment, and four
 * segments and merge outputs per level, so the engine's file bound covers a store of ten levels
 * (3^9 folds of 8 MiB) before the pool caps it; and the outbox's four files
 * ({@link Files}).
 */
const DATABASE_SUFFIXES = [
  "",
  ...Array.from({ length: 47 }, (_, at) => `-${at + 1}`),
  "-outbox-0",
  "-outbox-1",
  "-outbox-kept-0",
  "-outbox-kept-1",
] as const;

/**
 * Every file the store keeps, with the list of pack files its application names; a reset removes
 * all of them.
 */
const STORE_SUFFIXES = [...DATABASE_SUFFIXES, PACK_SUFFIX] as const;

/** A pack file streams into `<digest-name>.part`, which is renamed to its digest name once verified. */
const PART_SUFFIX = ".part";
const MANIFEST_SUFFIX = ".manifest";
const PLACED_FILE = /\.(?:sec|manifest)(?:\.part)?$/;
/** Held while a pack's files are listed, placed and pruned, so no worker prunes what another is placing. */
const PLACING = "convex-embedded:pack";

/** A pack file to place: its digest name, its length, and where its bytes are served from. */
export interface Placement {
  readonly file: string;
  readonly size: number;
  readonly source: URL;
}

/** A worker open phase as the artifact and store instance report them; `degraded` carries its kind. */
export type OpfsDebug = (phase: string, attributes?: Attributes) => void;
export type OpfsRoot = () => Promise<DirectoryHandle>;

/** The refusals of a file another context holds, which no other mode of asking avoids. */
const HELD_ACCESS_HANDLE: ReadonlySet<string | undefined> = new Set([
  "InvalidStateError",
  "NoModificationAllowedError",
  "UnknownError",
]);

/**
 * The origin-private file system as this package reaches it. The page asks it to persist and to
 * delete a database's files; the worker opens the same root and keeps every opened file's
 * exclusive sync access handle here under the numeric handle the WASM imports address it by.
 * A file is acquired once the scope's store lock is granted (`storeName`), but WebKit stops an
 * ended worker's lock manager and its access handles in no fixed order (`ScriptExecutionContext::
 * stopActiveDOMObjects` walks a `WeakHashSet`), each handle closing by a round trip through the
 * page's main thread, so the lock can be granted while some of the predecessor's handles are still
 * open, and nothing announces when the last closes: a leaving page has its worker `depart`, which
 * closes them before its lock goes. Once the root has answered, a file's failure is that
 * contention, left by a worker that ended without departing, or a transient fault (WebKit's
 * `UnknownError` names "an unknown transient reason"), refused as `StoreHeldError`, never a
 * context without OPFS, which only the root's refusal is: a context without OPFS does not open a
 * store.
 */
export class Opfs {
  private nextHandle = 0;
  private readonly byHandle = new Map<number, SyncAccessHandle>();
  private readonly byPath = new Map<string, { handle: number; sync: SyncAccessHandle }>();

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

  /**
   * Removes a database's files without opening them, so a page can reset what a worker owns, then
   * every slot beside them, its key's and each principal's (sync/keys.yaml, Slot), so the next open
   * fills fresh ones.
   */
  async delete(path: string): Promise<void> {
    const directory = await this.root();
    if (directory.removeEntry === undefined) {
      throw new EmbeddedError(
        "EMBEDDED_STORAGE",
        "ConvexEmbeddedClient browser storage requires OPFS removeEntry support.",
      );
    }
    await Promise.all(
      STORE_SUFFIXES.map(async (suffix) => {
        try {
          await directory.removeEntry?.(`${path}${suffix}`);
        } catch (error) {
          if (errorName(error) !== "NotFoundError") throw error;
        }
      }),
    );
    const slots: string[] = [];
    for await (const name of directory.keys())
      if (name.startsWith(`${path}-slot-`)) slots.push(name);
    await Promise.all(
      slots.map(async (name) => {
        try {
          await directory.removeEntry?.(name);
        } catch (error) {
          if (errorName(error) !== "NotFoundError") throw error;
        }
      }),
    );
  }

  /**
   * Opens every file the artifact's store keeps beside `path`, or holds none of them. The files
   * are acquired at once and numbered in `DATABASE_SUFFIXES` order once every one is held.
   */
  async database(path: string): Promise<void> {
    const paths = DATABASE_SUFFIXES.map((suffix) => `${path}${suffix}`).filter(
      (at) => !this.byPath.has(at),
    );
    const root = await this.root();
    const acquired = await Promise.allSettled(
      paths.map(async (at) => ({ path: at, sync: await exclusive(await fileHandle(root, at)) })),
    );
    const failure = acquired.find((result) => result.status === "rejected");
    if (failure !== undefined) {
      for (const result of acquired) {
        if (result.status === "fulfilled") closeQuietly(result.value.sync);
      }
      this.close();
      throw refusal(failure.reason);
    }
    for (const result of acquired) {
      if (result.status === "fulfilled") this.hold(result.value.path, result.value.sync);
    }
  }

  /**
   * Installs the pack files `placements` for the store at `path`, the sections at once and the
   * manifest after them: the store's list of them is written first, so no other worker prunes a
   * file while it is being placed; each file not yet whole is streamed into OPFS, verified by the
   * core of `instance` as its bytes arrive; and the files no store's list names are removed. Held
   * under one lock, whose grant is the event the placement waits for.
   */
  async install(
    path: string,
    placements: readonly Placement[],
    instance: WasmInstance,
  ): Promise<void> {
    await locks().request(PLACING, async () => {
      try {
        const root = await this.root();
        await this.list(root, `${path}${PACK_SUFFIX}`, placements);
        const sections = placements.filter(({ file }) => !file.endsWith(MANIFEST_SUFFIX));
        const placed = await Promise.allSettled(
          sections.map((placement) => this.place(root, placement, instance)),
        );
        const failure = placed.find((result) => result.status === "rejected");
        if (failure !== undefined) throw failure.reason;
        for (const placement of placements) {
          if (placement.file.endsWith(MANIFEST_SUFFIX)) await this.place(root, placement, instance);
        }
        await this.prune(root);
      } catch (error) {
        throw refusal(error);
      }
    });
  }

  private async list(
    root: DirectoryHandle,
    file: string,
    placements: readonly Placement[],
  ): Promise<void> {
    const writer = await exclusive(await fileHandle(root, file));
    try {
      const bytes = new TextEncoder().encode(placements.map((each) => each.file).join("\n"));
      writer.truncate(0);
      writer.write(bytes, { at: 0 });
      writer.flush();
    } finally {
      closeQuietly(writer);
    }
  }

  /**
   * Holds a read-only handle on the placed file under its digest name, which the core opens it
   * by. A file under that name is whole and verified: it only ever gets that name by the rename
   * that follows its verification.
   */
  private async place(
    root: DirectoryHandle,
    placement: Placement,
    instance: WasmInstance,
  ): Promise<void> {
    const { file, size } = placement;
    if (this.byPath.has(file)) return;
    if (!(await held(root, file, size))) await this.stream(root, placement, instance);
    const handle = await root.getFileHandle(file, { create: false });
    this.hold(file, await handle.createSyncAccessHandle({ mode: "read-only" }));
  }

  /**
   * Streams the file into a temporary name while the core verifies each chunk it writes (its
   * name's stem is the digest either way), and only once its bytes are whole and the digest's
   * renames it to its digest name; a file that is not what its name says is removed, and a crash
   * leaves only a temporary file, which the next prune removes.
   */
  private async stream(
    root: DirectoryHandle,
    { file, size, source }: Placement,
    instance: WasmInstance,
  ): Promise<void> {
    const part = `${file}${PART_SUFFIX}`;
    const handle = await fileHandle(root, part);
    if (typeof handle.move !== "function") {
      throw new StorageUnavailableError(
        "sync-access-missing",
        "ConvexEmbeddedClient browser storage requires OPFS FileSystemFileHandle.move support.",
      );
    }
    const verifier = new Verifier(instance, file);
    const writer = await exclusive(handle);
    try {
      writer.truncate(0);
      if ((await download(writer, source, verifier)) !== size) {
        throw new EmbeddedError(
          "EMBEDDED_STORAGE",
          `The device pack's file ${file} was not whole.`,
        );
      }
      writer.flush();
      verifier.finish();
    } catch (error) {
      verifier.abandon();
      closeQuietly(writer);
      await root.removeEntry?.(part);
      throw error;
    }
    closeQuietly(writer);
    // WebKit implements only the two-argument form, and throws `Not enough arguments` on `move(name)`.
    await handle.move(root, file);
  }

  /** Removes every placed file no store's list names; a file another worker holds stays. */
  private async prune(root: DirectoryHandle): Promise<void> {
    const names: string[] = [];
    for await (const name of root.keys()) names.push(name);
    const live = new Set<string>();
    for (const name of names) {
      if (!name.endsWith(PACK_SUFFIX)) continue;
      const listed = await (
        await (await root.getFileHandle(name, { create: false })).getFile()
      ).text();
      for (const file of listed.split("\n")) live.add(file);
    }
    for (const name of names) {
      if (!PLACED_FILE.test(name) || live.has(name)) continue;
      try {
        await root.removeEntry?.(name);
      } catch (error) {
        if (!HELD_ACCESS_HANDLE.has(errorName(error)) && errorName(error) !== "NotFoundError")
          throw error;
      }
    }
  }

  close(): void {
    for (const sync of this.byHandle.values()) closeQuietly(sync);
    this.byPath.clear();
    this.byHandle.clear();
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

  /**
   * The `size` bytes of the placed file `path` from `at`, the whole file when `size` is absent,
   * read in one call; a file not placed is an invariant.
   */
  bytes(path: string, at = 0, size?: number): Uint8Array<ArrayBuffer> {
    const sync = this.byPath.get(path)?.sync;
    if (sync === undefined) throw new EmbeddedInvariantError(`the file ${path} is not placed`);
    const bytes = new Uint8Array(size ?? sync.getSize() - at);
    if (sync.read(bytes, { at }) !== bytes.length)
      throw new EmbeddedInvariantError(`the placed file ${path} was not read whole`);
    return bytes;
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
}

function locks(): NonNullable<typeof navigator>["locks"] {
  if (typeof navigator === "undefined") {
    throw new StorageUnavailableError(
      "opfs-missing",
      "ConvexEmbeddedClient browser storage requires Web Locks.",
    );
  }
  return navigator.locks;
}

async function navigatorRoot(): Promise<DirectoryHandle> {
  if (typeof navigator === "undefined" || typeof navigator.storage?.getDirectory !== "function") {
    throw new StorageUnavailableError(
      "opfs-missing",
      "ConvexEmbeddedClient browser storage requires navigator.storage.getDirectory.",
    );
  }
  try {
    return await navigator.storage.getDirectory();
  } catch (cause) {
    throw new StorageUnavailableError(
      "opfs-refused",
      "ConvexEmbeddedClient browser storage is unavailable in this browsing context. Open the site in a context that provides OPFS, then reload and try again.",
      { cause },
    );
  }
}

async function held(root: DirectoryHandle, file: string, size: number): Promise<boolean> {
  try {
    return (await (await root.getFileHandle(file, { create: false })).getFile()).size === size;
  } catch (error) {
    if (errorName(error) === "NotFoundError") return false;
    throw error;
  }
}

async function fileHandle(root: DirectoryHandle, path: string): Promise<FileHandle> {
  const file = await root.getFileHandle(path, { create: true });
  if (typeof file.createSyncAccessHandle !== "function") {
    throw new StorageUnavailableError(
      "sync-access-missing",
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
    if (HELD_ACCESS_HANDLE.has(errorName(error))) throw error;
    return file.createSyncAccessHandle();
  }
}

/**
 * Streams what `source` answers into `writer` from its start, handing `verifier` each chunk as it
 * is written; answers how many bytes it wrote.
 */
async function download(
  writer: SyncAccessHandle,
  source: URL,
  verifier: Verifier,
): Promise<number> {
  try {
    // OPFS keeps the placed file under its digest, so an HTTP cache copy is never read again; and
    // a cache that cannot hold a body of unannounced length fails the fetch itself
    // (ERR_CACHE_WRITE_FAILURE, as Chromium's in-memory cache does for a chunked ICU section).
    const response = await fetch(source, { cache: "no-store" });
    if (!response.ok || response.body === null) {
      throw new EmbeddedError("EMBEDDED_STORAGE", `${source.href} could not be downloaded.`);
    }
    let at = 0;
    const reader = response.body.getReader();
    for (let chunk = await reader.read(); !chunk.done; chunk = await reader.read()) {
      at += writer.write(chunk.value, { at });
      verifier.update(chunk.value);
    }
    return at;
  } catch (cause) {
    if (cause instanceof EmbeddedError) throw cause;
    throw new EmbeddedError("EMBEDDED_STORAGE", `${source.href} could not be downloaded.`, {
      cause,
    });
  }
}

/**
 * A failure of the store's files as the client reports it: a file an ended worker still holds is
 * `StoreHeldError`, any other refusal of the file system `EMBEDDED_STORAGE`, never a DOMException.
 */
function refusal(error: unknown): EmbeddedError {
  if (error instanceof EmbeddedError) return error;
  if (HELD_ACCESS_HANDLE.has(errorName(error))) return new StoreHeldError({ cause: error });
  return new EmbeddedError(
    "EMBEDDED_STORAGE",
    `ConvexEmbeddedClient browser storage refused a store file: ${errorName(error) ?? String(error)}.`,
    { cause: error },
  );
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
