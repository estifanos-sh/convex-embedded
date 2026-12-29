import { readdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";

import type { Plugin } from "esbuild";

import { WIRE_SURFACE } from "../contract/generated";
import { compare } from "../lib/compare";
import { EmbeddedDefinitionError } from "../lib/error";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Counted, Entries } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Entries} */
const EXTENSIONS = [".js", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".jsx"];

/** {@link Counted} */
const INITIALIZED = 3;

/** {@link Counted} */
const COMPONENT = "_component/embedded";

/** {@link Counted} */
const APPLICATION = "_application";

/** {@link Counted} */
const PUSH = WIRE_SURFACE.endpoints.push;

/** {@link Counted} */
const KEYRINGS = "_embedded/keyrings";

/** {@link Counted} */
interface Output {
  readonly entry: string | undefined;
  readonly imports: readonly string[];
}

/** {@link Counted} {@link Guarded} */
export class Contexts {
  /** {@link Counted} */
  readonly reads: Readonly<Record<string, number>>;

  // docs/spec/runtime/bundler.yaml, Stripped
  constructor(reads: Readonly<Record<string, number>>) {
    this.reads = reads;
  }

  /** {@link Counted} */
  deployed(transports: string, mount: string): Record<string, number> {
    const named: Record<string, number> = {};
    for (const [module, count] of Object.entries(this.reads))
      named[
        module === PUSH || module === KEYRINGS
          ? module
          : module.startsWith(`${COMPONENT}/`)
            ? `_reference/childComponent/${mount}/${module.slice(COMPONENT.length + 1)}`
            : module.startsWith(`${APPLICATION}/`)
              ? module.slice(APPLICATION.length + 1)
              : `${transports}/${module}`
      ] = count;
    return named;
  }

  /** {@link Counted} */
  static async open(
    this: void,
    convexDir: string,
    transports: string,
    node: ReadonlySet<string>,
  ): Promise<Contexts> {
    const require = createRequire(path.join(convexDir, "convex.config.ts"));
    const component = path.dirname(require.resolve("@estifanos-sh/convex-embedded/convex.config"));
    const build = await Contexts.#esbuild(require);
    const reads: Record<string, number> = {};
    const prefix = `${path.relative(convexDir, transports).split(path.sep).join("/")}/`;
    const generated = prefix.slice(0, prefix.indexOf("/") + 1);
    const pushed = PUSH.slice(0, PUSH.indexOf(":"));
    for (const [module, count] of await Contexts.#bundled(build, convexDir, node))
      if (module.startsWith(prefix)) reads[module.slice(prefix.length)] = count;
      else if (module === pushed) reads[PUSH] = count;
      else if (module === KEYRINGS) reads[KEYRINGS] = count;
      else if (!module.startsWith(generated)) reads[`${APPLICATION}/${module}`] = count;
    for (const module of node) reads[`${APPLICATION}/${module}`] = 0;
    for (const [module, count] of await Contexts.#bundled(build, component, new Set()))
      reads[`${COMPONENT}/${module}`] = count;
    return new Contexts(reads);
  }

  /** {@link Counted} */
  static async #esbuild(
    this: void,
    require: NodeJS.Require,
  ): Promise<(options: object) => Promise<unknown>> {
    const convex = createRequire(require.resolve("convex/package.json"));
    const loaded: unknown = await import(pathToFileURL(convex.resolve("esbuild")).href);
    const build: unknown = Reflect.get(Object(loaded), "build");
    if (typeof build !== "function")
      throw new EmbeddedDefinitionError("The Convex CLI's esbuild exports no `build`.");
    return async (options) => await Promise.resolve(Reflect.apply(build, undefined, [options]));
  }

  /** {@link Counted} */
  static async #bundled(
    this: void,
    build: (options: object) => Promise<unknown>,
    dir: string,
    node: ReadonlySet<string>,
  ): Promise<Map<string, number>> {
    const entryPoints = await Contexts.#entries(dir, dir, node);
    const result = await build({
      entryPoints,
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      jsx: "automatic",
      // docs/spec/runtime/bundler.yaml, Counted
      absWorkingDir: dir,
      outdir: "out",
      outbase: dir,
      conditions: ["convex", "module"],
      plugins: [Contexts.#stubbed],
      write: false,
      splitting: true,
      chunkNames: "_deps/[hash]",
      treeShaking: true,
      minifySyntax: true,
      minifyIdentifiers: true,
      minifyWhitespace: false,
      keepNames: true,
      define: { "process.env.NODE_ENV": '"production"' },
      metafile: true,
      logLevel: "error",
    });
    const outputs = Contexts.#outputs(result);
    const counted = new Map<string, number>();
    for (const [name, output] of outputs) {
      if (output.entry === undefined) continue;
      const reached = new Set<string>([name]);
      const pending = [...output.imports];
      for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
        if (reached.has(next)) continue;
        reached.add(next);
        pending.push(...(outputs.get(next)?.imports ?? []));
      }
      const module = path
        .relative(dir, path.resolve(dir, output.entry))
        .split(path.sep)
        .join("/")
        .replace(/\.[^./]+$/, "");
      counted.set(module, reached.size + INITIALIZED);
    }
    return counted;
  }

  /** {@link Counted} */
  static readonly #stubbed: Plugin = {
    name: "convex-server-only",
    setup(build) {
      build.onResolve({ filter: /^server-only$/ }, (args) => ({
        path: args.path,
        namespace: "server-only-stub",
      }));
      build.onLoad({ filter: /.*/, namespace: "server-only-stub" }, () => ({
        contents: "",
        loader: "js",
      }));
    },
  };

  /** {@link Counted} */
  static #outputs(this: void, result: unknown): Map<string, Output> {
    const metafile: unknown = Reflect.get(Object(result), "metafile");
    const outputs: unknown = Reflect.get(Object(metafile), "outputs");
    if (typeof outputs !== "object" || outputs === null)
      throw new EmbeddedDefinitionError("The Convex CLI's esbuild answered no metafile.");
    const decoded = new Map<string, Output>();
    for (const [name, output] of Object.entries(outputs)) {
      if (name.endsWith(".map")) continue;
      const entry: unknown = Reflect.get(Object(output), "entryPoint");
      const imports: unknown = Reflect.get(Object(output), "imports");
      const statics: string[] = [];
      if (Array.isArray(imports))
        for (const item of imports) {
          const target: unknown = Reflect.get(Object(item), "path");
          const kind: unknown = Reflect.get(Object(item), "kind");
          const external: unknown = Reflect.get(Object(item), "external");
          if (typeof target === "string" && kind === "import-statement" && external !== true)
            statics.push(target);
        }
      decoded.set(name, { entry: typeof entry === "string" ? entry : undefined, imports: statics });
    }
    return decoded;
  }

  /** {@link Entries} {@link Counted} */
  static async #entries(
    this: void,
    root: string,
    dir: string,
    node: ReadonlySet<string>,
  ): Promise<string[]> {
    const found: string[] = [];
    const entries = await readdir(dir, { withFileTypes: true });
    entries.sort((a, b) => compare(a.name, b.name));
    for (const entry of entries) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        const nested = await readdir(file).then((names) => names.includes("convex.config.ts"));
        if (!nested) found.push(...(await Contexts.#entries(root, file, node)));
        continue;
      }
      if (!entry.isFile()) continue;
      const name = entry.name;
      const relative = path.relative(root, file).split(path.sep).join("/");
      if (
        !EXTENSIONS.some((extension) => relative.endsWith(extension)) ||
        relative.startsWith("_generated/") ||
        name.startsWith(".") ||
        name.startsWith("#") ||
        name === "schema.ts" ||
        name === "schema.js" ||
        (name.match(/\./g) ?? []).length > 1 ||
        relative.includes(" ") ||
        node.has(relative.replace(/\.[^./]+$/, ""))
      )
        continue;
      if (
        (name.endsWith(".ts") || name.endsWith(".tsx")) &&
        !/^\s{0,100}(import|export)/m.test(await readFile(file, "utf8"))
      )
        continue;
      found.push(file);
    }
    return found;
  }
}
