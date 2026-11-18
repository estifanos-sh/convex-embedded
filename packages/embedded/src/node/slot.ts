import { readFile, writeFile } from "node:fs/promises";

import type { Slot } from "../storage/slot";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The Node and Bun host's secret slot ({@link Rule}): each a file beside the store, readable and
 * writable by its owner alone (mode 0600), created exclusively, so a slot that holds a seed is
 * never written again. What it protects against is the disk's own encryption and the owner's file
 * permissions, nothing more.
 */
export class FileSlot implements Slot {
  /** `store` is the store's path; each slot lies beside it. */
  constructor(private readonly store: string) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    try {
      return new Uint8Array(await readFile(this.path(name)));
    } catch (error) {
      if (error instanceof Error && Reflect.get(error, "code") === "ENOENT") return undefined;
      throw error;
    }
  }

  async fill(name: string, secret: Uint8Array): Promise<void> {
    await writeFile(this.path(name), secret, { mode: 0o600, flag: "wx", flush: true });
  }

  private path(name: string): string {
    return `${this.store}-slot-${name}`;
  }
}
