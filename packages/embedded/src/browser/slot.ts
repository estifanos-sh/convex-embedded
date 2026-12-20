import { EmbeddedError, EmbeddedStorageError } from "../lib/error";
import type { Slot } from "../storage/slot";
import type { Wrapped } from "../../../../docs/spec/runtime/browser.yaml";
import type { Foreign } from "../../../../docs/spec/storage/cipher.md";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

interface Request<T> {
  readonly result: T;
  readonly error: unknown;
  onsuccess: (() => void) | null;
  onerror: (() => void) | null;
}

interface OpenRequest extends Request<Database> {
  onupgradeneeded: (() => void) | null;
}

interface Database {
  createObjectStore(name: string): void;
  transaction(store: string, mode: "readonly" | "readwrite"): { objectStore(name: string): Keys };
  close(): void;
}

interface Keys {
  get(key: string): Request<unknown>;
  add(value: unknown, key: string): Request<unknown>;
}

interface Handle {
  close(): void;
  flush(): void;
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
}

interface File {
  createSyncAccessHandle(): Promise<Handle>;
  move(directory: Directory, name: string): Promise<void>;
}

interface Directory {
  getFileHandle(name: string, options: { create: boolean }): Promise<File>;
  removeEntry(name: string): Promise<void>;
  keys(): AsyncIterable<string>;
}

declare const indexedDB: { open(name: string, version: number): OpenRequest } | undefined;
declare const navigator: { storage: { getDirectory(): Promise<Directory> } };

/** {@link Wrapped} */
const DATABASE = "convex-embedded-slots";
const KEYS = "keys";
const NONCE = 12;
/** {@link Wrapped} */
const WHOLE = NONCE + 32 + 16;

/** {@link Wrapped} {@link Rule} */
export class BrowserSlot implements Slot {
  /** {@link Wrapped} */
  constructor(private readonly store: string) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    await this.unfill(name);
    const sealed = await this.file(name);
    if (sealed === undefined) return undefined;
    if (sealed.length !== WHOLE)
      throw new EmbeddedError(
        "EMBEDDED_STORAGE",
        `the slot holds ${sealed.length} bytes, which no fill leaves`,
      );
    const key = (await this.key(false))?.key;
    return key === undefined ? undefined : await opened(sealed, name, key);
  }

  async fill(name: string, secret: Uint8Array): Promise<void> {
    await this.unfill(name);
    const held = await this.key(true);
    if (held === undefined) throw new EmbeddedError("EMBEDDED_STORAGE", "the slot's key is gone");
    const { key, fresh } = held;
    const nonce = crypto.getRandomValues(new Uint8Array(NONCE));
    const plain = new Uint8Array(secret);
    let sealed: Uint8Array;
    try {
      sealed = new Uint8Array(
        await crypto.subtle.encrypt(
          { name: "AES-GCM", iv: nonce, additionalData: new TextEncoder().encode(name) },
          key,
          plain,
        ),
      );
    } finally {
      plain.fill(0);
    }
    const standing = await this.file(name);
    if (standing !== undefined && standing.length === WHOLE && !fresh) {
      const held = await opened(standing, name, key);
      if (held !== undefined) {
        held.fill(0);
        throw new EmbeddedError("EMBEDDED_STORAGE", "the slot already holds a key");
      }
    }
    const root = await navigator.storage.getDirectory();
    const apart = await root.getFileHandle(`${this.path(name)}.filling`, { create: true });
    const handle = await apart.createSyncAccessHandle();
    try {
      handle.truncate(0);
      handle.write(nonce, { at: 0 });
      handle.write(sealed, { at: NONCE });
      handle.flush();
    } finally {
      handle.close();
    }
    if (standing !== undefined) await root.removeEntry(this.path(name));
    await apart.move(root, this.path(name));
  }

  async empty(name: string): Promise<void> {
    await this.unfill(name);
    await this.remove(this.path(name));
  }

  /** {@link Rule} */
  async clear(): Promise<void> {
    const root = await navigator.storage.getDirectory();
    const prefix = `${this.store}-slot-`;
    const names: string[] = [];
    for await (const name of root.keys()) if (name.startsWith(prefix)) names.push(name);
    for (const name of names) await this.remove(name);
  }

  /** {@link Wrapped} */
  private async unfill(name: string): Promise<void> {
    await this.remove(`${this.path(name)}.filling`);
  }

  /** {@link Wrapped} */
  private async remove(path: string): Promise<void> {
    const root = await navigator.storage.getDirectory();
    try {
      await root.removeEntry(path);
    } catch (error) {
      if (error instanceof Error && error.name === "NotFoundError") return;
      throw unavailable(error);
    }
  }

  /** {@link Wrapped} */
  private async file(name: string): Promise<Uint8Array<ArrayBuffer> | undefined> {
    const root = await navigator.storage.getDirectory();
    let handle: Handle;
    try {
      handle = await (
        await root.getFileHandle(this.path(name), { create: false })
      ).createSyncAccessHandle();
    } catch (error) {
      if (error instanceof Error && error.name === "NotFoundError") return undefined;
      throw unavailable(error);
    }
    try {
      const bytes = new Uint8Array(handle.getSize());
      handle.read(bytes, { at: 0 });
      return bytes;
    } catch (error) {
      throw unavailable(error);
    } finally {
      handle.close();
    }
  }

  /** {@link Wrapped} */
  private async key(create: boolean): Promise<{ key: CryptoKey; fresh: boolean } | undefined> {
    const database = await open().catch((error: unknown) => {
      throw unavailable(error);
    });
    try {
      const held = decodeKey(
        await settled(
          database.transaction(KEYS, "readonly").objectStore(KEYS).get(this.store),
        ).catch((error: unknown) => {
          throw unavailable(error);
        }),
      );
      if (held !== undefined) return { key: held, fresh: false };
      if (!create) return undefined;
      const fresh = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, [
        "encrypt",
        "decrypt",
      ]);
      try {
        await settled(
          database.transaction(KEYS, "readwrite").objectStore(KEYS).add(fresh, this.store),
        );
        return { key: fresh, fresh: true };
      } catch {
        const added = decodeKey(
          await settled(database.transaction(KEYS, "readonly").objectStore(KEYS).get(this.store)),
        );
        return added === undefined ? undefined : { key: added, fresh: false };
      }
    } finally {
      database.close();
    }
  }

  private path(name: string): string {
    return `${this.store}-slot-${name}`;
  }
}

function unavailable(error: unknown): EmbeddedError {
  return error instanceof EmbeddedError
    ? error
    : new EmbeddedStorageError("the slot could not be read", { cause: error });
}

/** {@link Wrapped} {@link Foreign} */
async function opened(
  sealed: Uint8Array<ArrayBuffer>,
  name: string,
  key: CryptoKey,
): Promise<Uint8Array | undefined> {
  try {
    return new Uint8Array(
      await crypto.subtle.decrypt(
        {
          name: "AES-GCM",
          iv: sealed.subarray(0, NONCE),
          additionalData: new TextEncoder().encode(name),
        },
        key,
        sealed.subarray(NONCE),
      ),
    );
  } catch (error) {
    if (error instanceof Error && error.name === "OperationError") return undefined;
    throw unavailable(error);
  }
}

function decodeKey(value: unknown): CryptoKey | undefined {
  return value instanceof CryptoKey ? value : undefined;
}

function open(): Promise<Database> {
  if (indexedDB === undefined)
    return Promise.reject(
      new EmbeddedError("EMBEDDED_STORAGE", "the browser's secret slot requires IndexedDB"),
    );
  const opening = indexedDB.open(DATABASE, 1);
  opening.onupgradeneeded = () => opening.result.createObjectStore(KEYS);
  return settled(opening);
}

function settled<T>(request: Request<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}
