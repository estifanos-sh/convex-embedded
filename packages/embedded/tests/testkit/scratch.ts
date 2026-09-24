import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/**
 * The directory one test file owns under the system temp dir: named by a random suffix, and
 * removed with everything in it when the file's tests end (`scratch.setup.ts` registers that).
 * `crates/storage/src/store/testkit.rs` is the same guard for the Rust tests.
 */
export class Scratch {
  static #dir: string | undefined;
  static #names = 0;

  static #root(): string {
    Scratch.#dir ??= mkdtempSync(join(tmpdir(), "convex-embedded-test-"));
    return Scratch.#dir;
  }

  /** A store path for `name`, distinct from every other this file has taken. */
  static path(name: string): string {
    Scratch.#names += 1;
    return join(Scratch.#root(), `${Scratch.#names}-${name}`);
  }

  /** A fresh directory for `name`. */
  static directory(name: string): string {
    const directory = Scratch.path(name);
    mkdirSync(directory);
    return directory;
  }

  static clear(): void {
    if (Scratch.#dir !== undefined) rmSync(Scratch.#dir, { recursive: true, force: true });
    Scratch.#dir = undefined;
  }
}
