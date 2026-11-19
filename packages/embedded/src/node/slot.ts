import { open, readFile, rename, stat } from "node:fs/promises";
import { dirname } from "node:path";

import { EmbeddedError } from "../lib/error";
import type { Slot } from "../storage/slot";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/** A whole slot: the 32-byte seed. */
const WHOLE = 32;

/**
 * The Node and Bun host's secret slot ({@link Rule}): each a file beside the store, readable and
 * writable by its owner alone (mode 0600), written whole apart from it, synced and renamed into
 * place, so a slot is absent or whole: one shorter than a whole slot was never filled, reads empty
 * and is filled again, and one that holds a seed is never written again. A read the file system
 * fails for any reason but the file's absence is refused `EMBEDDED_STORAGE`, never read empty. What
 * it protects against is the disk's own encryption and the owner's file permissions, nothing more.
 */
export class FileSlot implements Slot {
  /** `store` is the store's path; each slot lies beside it. */
  constructor(private readonly store: string) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await readFile(this.path(name)));
    } catch (error) {
      if (absent(error)) return undefined;
      throw unavailable(error);
    }
    return bytes.length < WHOLE ? undefined : bytes;
  }

  async fill(name: string, secret: Uint8Array): Promise<void> {
    const path = this.path(name);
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
