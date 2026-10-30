import { mkdir, readFile, rename, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { record, text } from "../lib/record";

/**
 * The device pack and ICU data a single executable carries, which the generated module exports as
 * `embeddedExecutable` where `Executable` appended it. The native core maps a pack by file path
 * and the executable's own files lie in its virtual filesystem, so a run places them on disk
 * first, once per pack digest.
 */
export class Carried {
  constructor(
    readonly digest: string,
    readonly root: string,
    readonly icu: string,
    readonly files: Readonly<Record<string, string>>,
    private readonly manifest: string,
  ) {}

  static decode(input: unknown): Carried | undefined {
    const carried = record(input);
    const digest = text(carried?.digest);
    const root = text(carried?.root);
    const icu = text(carried?.icu);
    const held = record(carried?.files);
    if (digest === undefined || root === undefined || icu === undefined || held === undefined)
      return undefined;
    const files: Record<string, string> = {};
    for (const [name, file] of Object.entries(held)) {
      const placed = text(file);
      if (placed === undefined) return undefined;
      files[name] = placed;
    }
    const manifest = files[root];
    return manifest === undefined ? undefined : new Carried(digest, root, icu, files, manifest);
  }

  /**
   * Places the pack's sections and ICU data in a directory named by the pack's digest, the
   * manifest last, and answers the manifest's path and the ICU data's. A file already placed at
   * its size stays, for every name but the manifest's is its content's digest.
   */
  async place(): Promise<{ root: string; icu: string }> {
    const dir = path.join(tmpdir(), "convex-embedded", this.digest);
    await mkdir(dir, { recursive: true });
    const icu = path.join(dir, "icu.dat");
    await Carried.copy(this.icu, icu);
    for (const [name, file] of Object.entries(this.files))
      if (name !== this.root) await Carried.copy(file, path.join(dir, name));
    const root = path.join(dir, this.root);
    await Carried.copy(this.manifest, root);
    return { root, icu };
  }

  /**
   * `from` at `to`, whole or not at all: a reader never maps a file another process is writing.
   * Read whole, since only `readFile` and `stat` reach the executable's files, not a copy or a stream.
   */
  private static async copy(from: string, to: string): Promise<void> {
    const size = (await stat(from)).size;
    try {
      if ((await stat(to)).size === size) return;
    } catch {
      // not placed yet
    }
    const staged = `${to}.${process.pid}.${crypto.randomUUID()}`;
    await writeFile(staged, await readFile(from));
    await rename(staged, to);
  }
}
