import { open, readFile, readdir, rename, rm, stat, unlink } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { EmbeddedError } from "../lib/error";
import type { Slot } from "../storage/slot";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/** A whole slot: the 32-byte seed. */
const WHOLE = 32;

/**
 * The Node and Bun host's secret slot ({@link Rule}): each a file beside the store, readable and
 * writable by its owner alone (mode 0600), written whole apart from it, synced and renamed into
 * place, so a slot is absent or whole, and one that holds a seed is never written again; the copy
 * a crash left apart is removed by the slot's next read, fill or empty. A read the
 * file system fails for any reason but the file's absence, or one that finds a file of another
 * length, which no fill leaves, is refused `EMBEDDED_STORAGE`, never read empty. What
 * it protects against is the disk's own encryption and the owner's file permissions, nothing more.
 */
export class FileSlot implements Slot {
  /** `store` is the store's path; each slot lies beside it. */
  constructor(private readonly store: string) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    await this.unfill(name);
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await readFile(this.path(name)));
    } catch (error) {
      if (absent(error)) return undefined;
      throw unavailable(error);
    }
    if (bytes.length === WHOLE) return bytes;
    bytes.fill(0);
    throw new EmbeddedError(
      "EMBEDDED_STORAGE",
      `the slot holds ${bytes.length} bytes, which no fill leaves`,
    );
  }

  async fill(name: string, secret: Uint8Array): Promise<void> {
    const path = this.path(name);
    await this.unfill(name);
    if ((await this.size(path)) >= WHOLE)
      throw new EmbeddedError("EMBEDDED_STORAGE", "the slot already holds a key");
    const apart = `${path}.filling`;
    const file = await open(apart, "w", 0o600);
    try {
      await file.writeFile(secret);
      await file.sync();
    } finally {
      await file.close();
    }
    await rename(apart, path);
    const directory = await open(dirname(path), "r");
    try {
      await directory.sync();
    } finally {
      await directory.close();
    }
  }

  async empty(name: string): Promise<void> {
    const path = this.path(name);
    const unfilled = await this.unfill(name);
    try {
      await unlink(path);
    } catch (error) {
      if (!absent(error)) throw unavailable(error);
      if (!unfilled) return;
    }
    const directory = await open(dirname(path), "r");
    try {
      await directory.sync();
    } finally {
      await directory.close();
    }
  }

  /**
   * Removes every slot beside the store, its key's and each principal's, which a reset of the store
   * clears; a store with none is cleared.
   */
  async clear(): Promise<void> {
    const directory = dirname(this.store);
    const prefix = `${basename(this.store)}-slot-`;
    try {
      for (const file of await readdir(directory))
        if (file.startsWith(prefix)) await rm(join(directory, file), { force: true });
    } catch (error) {
      if (absent(error)) return;
      throw unavailable(error);
    }
  }

  /** Removes the copy of the slot `name` a crash left apart, answering whether there was one. */
  private async unfill(name: string): Promise<boolean> {
    try {
      await unlink(`${this.path(name)}.filling`);
      return true;
    } catch (error) {
      if (absent(error)) return false;
      throw unavailable(error);
    }
  }

  /** The size of the file at `path`, 0 when there is none. */
  private async size(path: string): Promise<number> {
    try {
      return (await stat(path)).size;
    } catch (error) {
      if (absent(error)) return 0;
      throw unavailable(error);
    }
  }

  private path(name: string): string {
    return `${this.store}-slot-${name}`;
  }
}

/** Whether the file system said the file does not exist, the one answer a slot reads empty on. */
function absent(error: unknown): boolean {
  return error instanceof Error && Reflect.get(error, "code") === "ENOENT";
}

function unavailable(error: unknown): EmbeddedError {
  return new EmbeddedError("EMBEDDED_STORAGE", "the slot could not be read", { cause: error });
}
