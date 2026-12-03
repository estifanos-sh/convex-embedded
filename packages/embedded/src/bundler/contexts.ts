import { readdir, readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";

import type { Plugin } from "esbuild";

import { WIRE_SURFACE } from "../contract/generated";
import { compare } from "../lib/compare";
import { EmbeddedDefinitionError } from "../lib/error";
import type { Guarded, Replay } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** The files Convex bundles an entry point from (convex `bundler/index.ts`, `ENTRY_POINT_EXTENSIONS`). */
const EXTENSIONS = [".js", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".jsx"];

/**
 * The index ranges a context's initialization reads besides its modules (convex-backend
 * `isolate/src/environment/udf/phase.rs`, `initialize`, and `udf/src/environment.rs`,
 * `PreloadedEnvVars::load`, at 3d1e62a): the `_udf_config` row; the scope of its environment
 * variables, the deployment's `_environment_variables` for the app and its own `_components` row
 * for a component, whose bindings name no variable of the app's; and `_canonical_urls`, which its
 * system variables read.
 */
const INITIALIZED = 3;

/** The component the package installs as, whose functions a device names `_component/embedded/`. */
const COMPONENT = "_component/embedded";

/** The push endpoint, the root of every replay's transaction, whose module's context Convex adds
 * to that transaction as the push starts; keyed by its name, which no module id spells. */
const PUSH = WIRE_SURFACE.endpoints.push;

/** One output file of a bundle: the entry point it is, if any, and the outputs it imports. */
interface Output {
  readonly entry: string | undefined;
  readonly imports: readonly string[];
}

/**
 * {@link Guarded}: the index ranges each call of a module's function adds to its transaction as
 * Convex applies the reads that built the module's reused context, by the module a device names
 * the call by: an application module by its transport's, a component module by its own, and the
 * push endpoint's module, which starts every replay's transaction, by the endpoint ({@link Replay}). Each is
 * one `_modules` read for every module the entry's static imports reach in the bundle Convex
 * deploys, itself among them, plus what initialization reads; the bundle is built as the Convex
 * CLI builds it (`bundler/debugBundle.ts`, `innerEsbuild`), with the esbuild the CLI loads.
 */
export class Contexts {
  /** The index ranges each module's context adds to a call, by the module a device names it by. */
  readonly reads: Readonly<Record<string, number>>;

  // A plain field, not a parameter property: the packer runs under Node's type stripping.
  constructor(reads: Readonly<Record<string, number>>) {
    this.reads = reads;
  }

  /**
   * {@link reads} by the module a deployment's function reference names: an application module by
   * its transport's, under `transports`, and a component module by its path under the component
   * installed as `mount`, `_reference/childComponent/<mount>/<module>`.
   */
  deployed(transports: string, mount: string): Record<string, number> {
    const named: Record<string, number> = {};
    for (const [module, count] of Object.entries(this.reads))
      named[
        module === PUSH
          ? module
          : module.startsWith(`${COMPONENT}/`)
            ? `_reference/childComponent/${mount}/${module.slice(COMPONENT.length + 1)}`
            : `${transports}/${module}`
      ] = count;
    return named;
  }

  /**
   * The contexts of the application at `convexDir`, whose `"use node"` modules are `node` and
   * whose transports are under `transports`, and of the embedded component it installs.
   */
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
    const pushed = PUSH.slice(0, PUSH.indexOf(":"));
    for (const [module, count] of await Contexts.#bundled(build, convexDir, node))
      if (module.startsWith(prefix)) reads[module.slice(prefix.length)] = count;
      else if (module === pushed) reads[PUSH] = count;
    for (const [module, count] of await Contexts.#bundled(build, component, new Set()))
      reads[`${COMPONENT}/${module}`] = count;
    return new Contexts(reads);
  }

  /** The `build` of the esbuild the Convex CLI resolves, which decides its chunks. */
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

  /** Each isolate entry point of `dir` by module id, with its context's reads. */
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
        .relative(dir, path.resolve(output.entry))
        .split(path.sep)
        .join("/")
        .replace(/\.[^./]+$/, "");
      counted.set(module, reached.size + INITIALIZED);
    }
    return counted;
  }

  /** convex `bundler/serverOnly.ts`: `server-only` bundles as an empty module. */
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

  /** The outputs of an esbuild result's metafile, each with the outputs it imports statically. */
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

  /**
   * convex `bundler/index.ts`, `walkDir`, `entryPoints` and `entryPointsByEnvironment`: every file
   * under `dir` Convex deploys as an isolate module, skipping a nested component's directory and
   * the `"use node"` modules `node` names.
   */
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
