import { readdir, stat } from "node:fs/promises";
import path from "node:path";

import { packaged } from "../lib/packaged";
import type { Application } from "./application";
import type { Bundle } from "./bundle";
import { Packer } from "./packer";
import type { Watched } from "../../../../docs/spec/runtime/bundler.yaml";

const LOCKFILES = [
  "pnpm-lock.yaml",
  "package-lock.json",
  "npm-shrinkwrap.json",
  "yarn.lock",
  "bun.lock",
  "bun.lockb",
];

const DECLARATION = /\.d\.[cm]?ts$/;

/** {@link Watched} */
export class Inputs {
  constructor(
    private readonly application: Application,
    private readonly bundle: Bundle,
  ) {}

  async list(): Promise<string[]> {
    const files = new Set<string>(this.bundle.files);
    const { root, convexDir } = this.application;
    const candidates = [
      path.join(root, "package.json"),
      path.join(root, "tsconfig.json"),
      path.join(convexDir, "tsconfig.json"),
      new Packer().binary,
    ];
    for (let at = root; ; at = path.dirname(at)) {
      const found = LOCKFILES.map((name) => path.join(at, name));
      const held = await Promise.all(found.map((file) => Inputs.file(file)));
      if (held.some(Boolean)) {
        candidates.push(...found);
        break;
      }
      if (path.dirname(at) === at) break;
    }
    for (const file of candidates) if (await Inputs.file(file)) files.add(file);
    const dist = packaged();
    if (dist !== undefined) for (const file of await Inputs.under(dist, dist)) files.add(file);
    return [...files].sort();
  }

  private static async file(file: string): Promise<boolean> {
    return (await stat(file).catch(() => undefined))?.isFile() ?? false;
  }

  private static async under(dist: string, dir: string): Promise<string[]> {
    const entries = await readdir(dir, { withFileTypes: true });
    const nested = await Promise.all(
      entries.map(async (entry) => {
        const file = path.join(dir, entry.name);
        if ((dir === dist && entry.name === "native") || DECLARATION.test(entry.name)) return [];
        return entry.isDirectory() ? Inputs.under(dist, file) : [file];
      }),
    );
    return nested.flat();
  }
}
