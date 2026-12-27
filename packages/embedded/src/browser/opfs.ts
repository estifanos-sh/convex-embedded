import {
  decodeStorageCode,
  EmbeddedError,
  EmbeddedInvariantError,
  EmbeddedStorageError,
  StorageUnavailableError,
  StoreHeldError,
} from "../lib/error";
import { record } from "../lib/record";
import type { Attributes } from "../client/trace";
import type { WasmInstance } from "./instance";
import { BrowserSlot } from "./slot";
import { Verifier } from "./verifier";
import { STORE_FILES } from "../lib/files";
import type { Depart, Held, Reset } from "../../../../docs/spec/storage/opfs.md";
import type { Storage } from "../../../../docs/spec/errors/codes.yaml";
import type { Slot } from "../../../../docs/spec/sync/keys.yaml";
import type { Files, Installed, Leased, Opened } from "../../../../docs/spec/runtime/browser.yaml";
import type { Persisted } from "../../../../docs/spec/runtime/client.yaml";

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
        persisted?: () => Promise<boolean>;
      };
      locks: { request<T>(name: string, work: () => Promise<T>): Promise<T> };
    };

/** {@link Installed} */
const PACK_SUFFIX = ".pack";

/** {@link Files} */
const DATABASE_SUFFIXES = [
  "",
  ...Array.from({ length: STORE_FILES.pool - 1 }, (_, at) => `-${at + 1}`),
  ...STORE_FILES.outbox.map((suffix) => `-${suffix}`),
] as const;

/** {@link Installed} */
const PART_SUFFIX = ".part";
const MANIFEST_SUFFIX = ".manifest";
const PLACED_FILE = /\.(?:sec|manifest)(?:\.part)?$/;
/** {@link Installed} */
const PLACING = "convex-embedded:pack";

/** {@link Installed} */
export interface Placement {
  readonly file: string;
  readonly size: number;
  readonly source: URL;
}

/** {@link Opened} */
export type OpfsDebug = (phase: string, attributes?: Attributes) => void;
export type OpfsRoot = () => Promise<DirectoryHandle>;

/** {@link Files} */
const HELD_ACCESS_HANDLE: ReadonlySet<string | undefined> = new Set([
  "InvalidStateError",
  "NoModificationAllowedError",
  "UnknownError",
]);

/** {@link Files} {@link Leased} {@link Depart} {@link Held} */
export class Opfs {
  private nextHandle = 0;
  private readonly byHandle = new Map<number, SyncAccessHandle>();
  private readonly byPath = new Map<string, { handle: number; sync: SyncAccessHandle }>();

  constructor(
    /** {@link Opened} */
    public debug?: OpfsDebug,
    private readonly root: OpfsRoot = navigatorRoot,
  ) {}

  /** {@link Persisted} */
  persisted(): Promise<boolean> {
    if (typeof navigator === "undefined" || typeof navigator.storage?.persisted !== "function")
      return Promise.resolve(false);
    return navigator.storage.persisted().catch(() => false);
  }

  /** {@link Files} {@link Persisted} */
  persist(): Promise<boolean> {
    if (typeof navigator === "undefined" || typeof navigator.storage?.persist !== "function")
      return Promise.resolve(false);
    return navigator.storage.persist().catch(() => false);
  }

  /** {@link Reset} */
  async delete(path: string): Promise<void> {
    const directory = await this.root();
    await Promise.all(DATABASE_SUFFIXES.map((suffix) => removed(directory, `${path}${suffix}`)));
    await this.unlist(path);
  }

  /** {@link Reset}; {@link Slot} */
  async unlist(path: string): Promise<void> {
    await removed(await this.root(), `${path}${PACK_SUFFIX}`);
    await new BrowserSlot(path).clear();
  }

  /** {@link Files} */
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

  /** {@link Installed} */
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

  /** {@link Installed} */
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

  /** {@link Installed} */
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
    // docs/spec/runtime/browser.yaml, Installed
    await handle.move(root, file);
  }

  /** {@link Installed} */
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

  /** {@link Files} */
  imports(memory: { buffer: ArrayBufferLike }): Record<string, unknown> {
    const path = (ptr: number, len: number) => getString(memory, ptr, len);
    const bytes = (ptr: number, len: number) => getBytes(memory, ptr, len);
    return {
      opfs_get_file: guarded(
        (ptr: number, len: number) => this.byPath.get(path(ptr, len))?.handle ?? -404,
      ),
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
      opfs_size: guarded((handle: number) => this.held(handle).getSize()),
    };
  }

  /** {@link Installed} */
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

async function removed(directory: DirectoryHandle, name: string): Promise<void> {
  if (directory.removeEntry === undefined) {
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      "ConvexEmbeddedClient browser storage requires OPFS removeEntry support.",
    );
  }
  try {
    await directory.removeEntry(name);
  } catch (error) {
    if (errorName(error) !== "NotFoundError") throw error;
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

/** {@link Files} */
async function exclusive(file: FileHandle): Promise<SyncAccessHandle> {
  try {
    return await file.createSyncAccessHandle({ mode: "readwrite" });
  } catch (error) {
    if (HELD_ACCESS_HANDLE.has(errorName(error))) throw error;
    return file.createSyncAccessHandle();
  }
}

/** {@link Installed} */
async function download(
  writer: SyncAccessHandle,
  source: URL,
  verifier: Verifier,
): Promise<number> {
  try {
    // docs/spec/runtime/browser.yaml, Installed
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
    throw new EmbeddedStorageError(`${source.href} could not be downloaded.`, { cause });
  }
}

/** {@link Files} {@link Held} */
function refusal(error: unknown): EmbeddedError {
  if (error instanceof EmbeddedError) return error;
  if (HELD_ACCESS_HANDLE.has(errorName(error))) return new StoreHeldError({ cause: error });
  return new EmbeddedStorageError(
    `ConvexEmbeddedClient browser storage refused a store file: ${errorName(error) ?? String(error)}.`,
    { cause: error },
  );
}

function closeQuietly(sync: SyncAccessHandle): void {
  try {
    sync.close();
  } catch {}
}

/** {@link Storage} */
function guarded<A extends number[]>(call: (...args: A) => number): (...args: A) => number {
  return (...args) => {
    try {
      return call(...args);
    } catch (error) {
      return decodeStorageCode(error) === "full" ? -2 : -1;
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
  return new TextDecoder("utf-8", { ignoreBOM: true }).decode(copy);
}
