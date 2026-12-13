import { open, readFile, readdir, rename, rm, stat, unlink } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { EmbeddedError } from "../lib/error";
import type { Slot } from "../storage/slot";
import type { Filed } from "../../../../docs/spec/runtime/node.yaml";

/** {@link Filed} */
const WHOLE = 32;

/** {@link Filed} */
export class FileSlot implements Slot {
  /** {@link Filed} */
  constructor(private readonly store: string) {}

  async read(name: string): Promise<Uint8Array | undefined> {
    await this.unfill(name);
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await readFile(this.path(name)));
    } catch (error) {
      if (absent(error)) return undefined;
      throw unavailable(this.path(name), error);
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
    try {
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
    } catch (error) {
      throw new EmbeddedError("EMBEDDED_STORAGE", `the slot ${path} could not be filled`, {
        cause: error,
      });
    }
  }

  async empty(name: string): Promise<void> {
    const path = this.path(name);
    const unfilled = await this.unfill(name);
    try {
      await unlink(path);
    } catch (error) {
      if (!absent(error)) throw unavailable(path, error);
      if (!unfilled) return;
    }
    const directory = await open(dirname(path), "r");
    try {
      await directory.sync();
    } finally {
      await directory.close();
    }
  }

  /** {@link Filed} */
  async clear(): Promise<void> {
    const directory = dirname(this.store);
    const prefix = `${basename(this.store)}-slot-`;
    try {
      for (const file of await readdir(directory))
        if (file.startsWith(prefix)) await rm(join(directory, file), { force: true });
    } catch (error) {
      if (absent(error)) return;
      throw unavailable(directory, error);
    }
  }

  /** {@link Filed} */
  private async unfill(name: string): Promise<boolean> {
    try {
      await unlink(`${this.path(name)}.filling`);
      return true;
    } catch (error) {
      if (absent(error)) return false;
      throw unavailable(`${this.path(name)}.filling`, error);
    }
  }

  private async size(path: string): Promise<number> {
    try {
      return (await stat(path)).size;
    } catch (error) {
      if (absent(error)) return 0;
      throw unavailable(path, error);
    }
  }

  private path(name: string): string {
    return `${this.store}-slot-${name}`;
  }
}

/** {@link Filed} */
function absent(error: unknown): boolean {
  return error instanceof Error && Reflect.get(error, "code") === "ENOENT";
}

function unavailable(path: string, error: unknown): EmbeddedError {
  return new EmbeddedError("EMBEDDED_STORAGE", `the slot ${path} could not be read`, {
    cause: error,
  });
}
