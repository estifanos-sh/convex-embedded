import { EmbeddedError } from "../lib/error";
import type { Slot } from "../storage/slot";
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

/** The database each store's wrapping key is kept in, under the store's path. */
const DATABASE = "convex-embedded-slots";
const KEYS = "keys";
const NONCE = 12;
/** A whole slot: the nonce, the sealed 32-byte seed and its 16-byte tag. */
const WHOLE = NONCE + 32 + 16;

/**
 * The browser's secret slot ({@link Rule}): each slot an OPFS file beside the store, its seed
 * sealed with AES-GCM under a non-extractable key the store keeps in IndexedDB, the slot's name
 * its additional data. The key is non-extractable to JavaScript alone: on a stolen laptop the
 * slot is as safe as the disk's encryption, no more. A slot is written whole apart from its file
 * and moved into place, so it is absent or whole, and the copy a crash left apart is removed by
 * the slot's next read, fill or empty: one of any other length is a read that fails,
 * refused `EMBEDDED_STORAGE` as a read OPFS or IndexedDB fails is, its bytes left as they lie. A slot
 * sealed under a key the store no longer holds (IndexedDB cleared, OPFS kept) holds nothing any key
 * here opens, so it reads empty and is filled again. A slot that holds a seed this store can read
 * is never written again.
 */
export class BrowserSlot implements Slot {
  /** `store` is the store's path, which its wrapping key and its slots' files are named by. */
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

  /** Removes the copy of the slot `name` a crash left apart, beside its file. */
  private async unfill(name: string): Promise<void> {
    await this.remove(`${this.path(name)}.filling`);
  }

  /** Removes the file `path`, an absent one removed already. */
  private async remove(path: string): Promise<void> {
    const root = await navigator.storage.getDirectory();
    try {
      await root.removeEntry(path);
    } catch (error) {
      if (error instanceof Error && error.name === "NotFoundError") return;
      throw unavailable(error);
    }
  }

  /** The slot file's bytes, none when it does not exist. */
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

  /**
   * The store's wrapping key, `fresh` when this call made it: none when it has none and `create`
   * is false. A key two openers generated at once is the first one added; the other reads it
   * back, not fresh.
   */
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
    : new EmbeddedError("EMBEDDED_STORAGE", "the slot could not be read", { cause: error });
}

/**
 * The seed `sealed` holds under `key`, none when its tag does not hold: a slot another key sealed,
 * as a store another key sealed is foreign (storage/cipher.md, Foreign).
 */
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
