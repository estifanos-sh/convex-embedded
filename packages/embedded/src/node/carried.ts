import { mkdir, readFile, rename, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

import { EmbeddedError, errorMessage } from "../lib/error";
import { record, text } from "../lib/record";
import type { Bridged } from "../../../../docs/spec/errors/codes.yaml";

export class Carried {
  constructor(
    readonly digest: string,
    readonly root: string,
    readonly icu: string,
    readonly files: Readonly<Record<string, string>>,
    private readonly manifest: string,
    private readonly key: string | undefined,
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
    return manifest === undefined
      ? undefined
      : new Carried(digest, root, icu, files, manifest, text(carried?.key));
  }

  /** {@link Bridged} */
  async place(): Promise<{ root: string; icu: string; key?: string }> {
    try {
      return await this.#place();
    } catch (error) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `The runtime's files could not be placed: ${errorMessage(error)}`,
        { cause: error },
      );
    }
  }

  async #place(): Promise<{ root: string; icu: string; key?: string }> {
    const dir = path.join(tmpdir(), "convex-embedded", this.digest);
    await mkdir(dir, { recursive: true });
    const icu = path.join(dir, "icu.dat");
    await Carried.copy(this.icu, icu);
    for (const [name, file] of Object.entries(this.files))
      if (name !== this.root) await Carried.copy(file, path.join(dir, name));
    const root = path.join(dir, this.root);
    await Carried.copy(this.manifest, root);
    return { root, icu, ...(this.key === undefined ? {} : { key: this.key }) };
  }

  private static async copy(from: string, to: string): Promise<void> {
    const size = (await stat(from)).size;
    try {
      if ((await stat(to)).size === size) return;
    } catch {}
    const staged = `${to}.${process.pid}.${crypto.randomUUID()}`;
    await writeFile(staged, await readFile(from));
    await rename(staged, to);
  }
}
