import { realpathSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { EmbeddedDefinitionError } from "../lib/error";
import { record, text } from "../lib/record";
import type { Packed } from "./packer";
import type { Plugin } from "./plugin";

/** What the embedding reads of `Bun.build`'s plugin builder and adds to it. */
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
/** `new URL("./relative", import.meta.url)`: how a module names a file beside it. */
const REFERENCE = /new URL\(\s*(["'])(\.\.?\/[^"'\n]+)\1\s*,\s*import\.meta\.url\s*,?\s*\)/g;

/**
 * What a single-file executable carries beside the application's entry: the store's worker
 * thread, the generated application module the client names, and each device-only module that
 * module names by specifier. Each is an entrypoint of its own, at its source's place under the
 * build's root, and every `new URL(…, import.meta.url)` naming one of them is rewritten to where
 * the executable holds it, since inside it `import.meta.url` of a bundled module is the
 * executable's entry, not the module's file.
 */
export class Executable {
  constructor(private readonly plugin: Plugin) {}

  /** Adds the embedded entrypoints and their references to a `Bun.build` that compiles. */
  async bun(build: BunBuild): Promise<void> {
    const { config } = build;
    const base = Executable.base(config.compile);
    if (base === undefined) return;
    const bundle = await this.plugin.open();
    const embedded = [
      // Relative to the package's built `dist/`, where this module's code lands.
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

  /**
   * The export the generated module gains in an executable: the pack's sections and manifest and
   * the package's ICU data as embedded files, by the names a host places them under
   * (`node/carried.ts`).
   */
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
export const embeddedExecutable = {
  digest: ${JSON.stringify(pack.digest)},
  root: ${JSON.stringify(pack.root)},
  icu: carriedIcu,
  files: { ${names.join(", ")} },
};
`;
  }

  /**
   * Where an executable compiled for `compile`'s target holds its embedded modules, or
   * `undefined` when the build does not compile.
   */
  private static base(compile: unknown): string | undefined {
    if (compile === undefined || compile === false) return undefined;
    const target = text(compile) ?? text(record(compile)?.target);
    const windows =
      target === undefined ? process.platform === "win32" : target.includes("windows");
    return windows ? "file:///B:/~BUN/root/" : "file:///$bunfs/root/";
  }
}

/** The deepest directory holding every one of `files`. */
function ancestor(files: readonly string[]): string {
  let root = path.dirname(files[0] ?? path.resolve());
  for (const file of files) {
    while (path.relative(root, file).startsWith("..")) root = path.dirname(root);
  }
  return root;
}
