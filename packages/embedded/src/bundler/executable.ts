import { realpathSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { EmbeddedDefinitionError } from "../lib/error";
import { record, text } from "../lib/record";
import type { Packed } from "./packer";
import type { Plugin } from "./plugin";

/** {@link Carried} */
export interface BunBuild {
  readonly config: { entrypoints: string[]; root?: string; compile?: unknown };
  onLoad(
    options: { filter: RegExp; namespace?: string },
    callback: (args: {
      path: string;
      loader: string;
    }) => Promise<{ contents: string; loader: string } | undefined>,
  ): unknown;
}

const SOURCE_EXTENSION = /\.[cm]?[jt]sx?$/;
/** {@link Carried} */
const REFERENCE = /new URL\(\s*(["'])(\.\.?\/[^"'\n]+)\1\s*,\s*import\.meta\.url\s*,?\s*\)/g;

/** {@link Carried} */
export class Executable {
  constructor(private readonly plugin: Plugin) {}

  /** {@link Carried} */
  async bun(build: BunBuild): Promise<void> {
    const { config } = build;
    const base = Executable.base(config.compile);
    if (base === undefined) return;
    const bundle = await this.plugin.open();
    const embedded = [
      // docs/spec/runtime/bundler.yaml, Carried
      fileURLToPath(new URL("./bun/worker.mjs", import.meta.url)),
      bundle.project.generatedPath,
      ...Object.values(bundle.localModules).map(({ file }) => file),
    ].map((file) => realpathSync(file));
    const entrypoints = config.entrypoints.map((entry) => realpathSync(path.resolve(entry)));
    config.entrypoints.push(...embedded.filter((file) => !entrypoints.includes(file)));
    const root =
      config.root === undefined
        ? ancestor([...entrypoints, ...embedded])
        : path.resolve(config.root);
    config.root = root;
    const places = new Map<string, string>();
    for (const file of embedded) {
      const relative = path.relative(root, file);
      if (relative.startsWith("..") || path.isAbsolute(relative)) {
        throw new EmbeddedDefinitionError(
          `${file} lies outside the build's root ${root}; set root to a directory that holds it.`,
        );
      }
      const place = relative.split(path.sep).join("/").replace(SOURCE_EXTENSION, ".js");
      places.set(file.replace(SOURCE_EXTENSION, ""), new URL(place, base).href);
    }
    const generated = realpathSync(bundle.project.generatedPath);
    const carried = bundle.pack === undefined ? "" : Executable.carried(bundle.pack);
    build.onLoad({ filter: SOURCE_EXTENSION }, async ({ path: file, loader }) => {
      const source = await readFile(file, "utf8");
      const appended = file === generated ? carried : "";
      if (!source.includes("import.meta.url") && appended === "") return undefined;
      const contents =
        source.replace(REFERENCE, (reference, _quote, specifier: string) => {
          const target = path.resolve(path.dirname(file), specifier).replace(SOURCE_EXTENSION, "");
          const place = places.get(target);
          return place === undefined ? reference : `new URL(${JSON.stringify(place)})`;
        }) + appended;
      return contents === source ? undefined : { contents, loader };
    });
  }

  /** {@link Carried} */
  private static carried(pack: Packed): string {
    const files = Object.entries(pack.files);
    const imports = files.map(
      ([, { file }], at) =>
        `import carried${at} from ${JSON.stringify(file)} with { type: "file" };`,
    );
    const names = files.map(([name], at) => `${JSON.stringify(name)}: carried${at}`);
    return `
${imports.join("\n")}
import carriedIcu from ${JSON.stringify(pack.icu.file)} with { type: "file" };
import type { Carried } from "../../../../docs/spec/runtime/bundler.yaml";
export const embeddedExecutable = {
  digest: ${JSON.stringify(pack.digest)},
  root: ${JSON.stringify(pack.root)},
  icu: carriedIcu,${pack.key === undefined ? "" : `\n  key: ${JSON.stringify(pack.key)},`}
  files: { ${names.join(", ")} },
};
`;
  }

  /** {@link Carried} */
  private static base(compile: unknown): string | undefined {
    if (compile === undefined || compile === false) return undefined;
    const target = text(compile) ?? text(record(compile)?.target);
    const windows =
      target === undefined ? process.platform === "win32" : target.includes("windows");
    return windows ? "file:///B:/~BUN/root/" : "file:///$bunfs/root/";
  }
}

/** {@link Carried} */
function ancestor(files: readonly string[]): string {
  let root = path.dirname(files[0] ?? path.resolve());
  for (const file of files) {
    while (path.relative(root, file).startsWith("..")) root = path.dirname(root);
  }
  return root;
}
