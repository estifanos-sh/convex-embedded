import { compare } from "../lib/compare";
import { mkdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";

import { build, type BuildOptions, type Plugin } from "esbuild";
import { parseSync } from "oxc-parser";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Wasm } from "../../../../docs/spec/runtime/globals.yaml";

/**
 * What the deployment holds that the pack names and never holds: its functions by Convex path
 * and kind, its tables, and the index ranges each module's reused context adds to a call
 * (`Contexts`).
 */
export interface Hosted {
  functions: Record<string, "query" | "mutation" | "action">;
  tables: string[];
  contexts: Record<string, number>;
}

/** The pack's entry module, which the engine evaluates first. */
export const DEVICE_ENTRY = "entry.js";
/**
 * Where in a pack the shim's bundle sits beside the application's: under `shim/`, which the pack
 * compiler places in its own section and compiles without its source (`crates/runtime`).
 */
const SHIM = "shim/root";
/**
 * The shim's chunks, each in `chunks/` beside its root (`dist/runtime/chunks/<name>.mjs`) and
 * bundled apart from it: the engine evaluates one when the shim first reaches it
 * (`crates/runtime/src/native/shim.rs`).
 */
const CHUNKS = ["streams", "inspect"];
const APP = "app";

/**
 * The bundler's device output: an application's device functions and the shim
 * (`src/runtime`) as the ES modules a pack holds, which the pack compiler (`crates/runtime`,
 * `pack`) turns into QuickJS bytecode. The entry imports the shim, so the globals Convex's runtime
 * defines exist before any application module evaluates, and registers each function module
 * under its Convex module id by the pack module that holds it, which the engine evaluates at the
 * first call of one of its functions, as Convex loads only the called function's module.
 *
 * The application is bundled as Convex's CLI bundles it for its runtime (convex 1.47,
 * `src/bundler/index.ts` `entryPoints` and `bundle`, `debugBundle.ts` `innerEsbuild`, `wasm.ts`):
 * by the esbuild the convex package pins, its modules the entry points in the CLI's order, ES
 * modules split into `_deps` chunks, `esnext`, the `convex` and `module` conditions, minified
 * syntax and identifiers with names kept, `process.env.NODE_ENV` defined as `"production"`,
 * and `async_hooks` read from the globals. Its modules are then the bytes Convex deploys: a
 * function's text, a callee's printed name and every name an error carries are the same in both
 * runtimes. The shim is bundled apart, so it never changes them.
 *
 * A device runs no WebAssembly ({@link Wasm}).
 */
export class Device {
  /** The shim's root module (`dist/runtime/root.mjs`, built from `src/runtime`). */
  private readonly root: string;
  /** The application's functions directory, the base of its module ids. */
  private readonly dir: string;
  /** Each function module's Convex module id and its source file. */
  private readonly modules: Record<string, string>;
  /** Further resolution the application's build needs (the embedded graph's server entry). */
  private readonly plugins: Plugin[];
  /** The deployment's own functions and tables, which the pack names and never holds. */
  private readonly hosted: Hosted;

  // Plain fields, not parameter properties: the repository's scripts load this module with
  // Node's type stripping, which erases types but transforms nothing.
  constructor(
    root: string,
    dir: string,
    modules: Record<string, string>,
    plugins: Plugin[] = [],
    hosted: Hosted = { functions: {}, tables: [], contexts: {} },
  ) {
    this.root = root;
    this.dir = dir;
    this.modules = modules;
    this.plugins = plugins;
    this.hosted = hosted;
  }

  /**
   * The entry module's source: the shim, then each module registered by its id as the pack module
   * that holds it, which the engine evaluates when a call first reaches one of its functions, and
   * the deployment's own functions by path and tables by name, which the device never runs or
   * holds.
   */
  get entry(): string {
    const registry = Object.keys(this.modules)
      .sort()
      .map((id) => {
        const file = path
          .relative(this.dir, this.modules[id] ?? "")
          .split(path.sep)
          .join("/");
        return `  ${JSON.stringify(id)}: ${JSON.stringify(`${APP}/${file.replace(/\.[^./]+$/, "")}.js`)},`;
      });
    const { functions, tables, contexts } = this.hosted;
    const hosted = {
      functions: Object.fromEntries(Object.entries(functions).sort(([a], [b]) => compare(a, b))),
      tables: [...tables].sort(),
      contexts: Object.fromEntries(Object.entries(contexts).sort(([a], [b]) => compare(a, b))),
    };
    return [
      `import { device } from ${JSON.stringify(`./${SHIM}.js`)};`,
      "device.start({",
      ...registry,
      `}, ${JSON.stringify(hosted)});`,
      "",
    ].join("\n");
  }

  /** Bundles the device output into `out`, one `.js` file a module, entered at `entry.js`. */
  async write(out: string): Promise<string[]> {
    await rm(out, { force: true, recursive: true });
    await mkdir(out, { recursive: true });
    const files: string[] = [];
    const wasm: string[] = [];
    const app = await build({
      entryPoints: Object.values(this.modules).sort(convex),
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      jsx: "automatic",
      outdir: path.join(out, APP),
      outbase: this.dir,
      conditions: ["convex", "module"],
      plugins: [SHIMS, ...this.plugins, refuseWasm(wasm)],
      write: false,
      splitting: true,
      chunkNames: path.join("_deps", "[hash]"),
      treeShaking: true,
      minifySyntax: true,
      minifyIdentifiers: true,
      keepNames: true,
      define: { "process.env.NODE_ENV": '"production"' },
      logLevel: "warning",
    });
    const [imported] = wasm;
    if (imported !== undefined) {
      throw new EmbeddedDefinitionError(
        `device functions import ${imported}: a device runs no WebAssembly, so this function belongs in an action or on the deployment`,
      );
    }
    for (const file of app.outputFiles) {
      if (readsWebAssembly(file.path, file.text)) {
        throw new EmbeddedDefinitionError(
          `device module ${path.relative(path.join(out, APP), file.path)} reads WebAssembly: a device runs no WebAssembly, so this function belongs in an action or on the deployment`,
        );
      }
    }
    const options = {
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      outdir: out,
      write: false,
      minifySyntax: true,
      minifyWhitespace: true,
      logLevel: "warning",
    } satisfies BuildOptions;
    const shim = await build({ ...options, entryPoints: { [SHIM]: this.root } });
    // Convex's runtime evaluates these packages as it starts, before its shim defines a global,
    // and each probes a global once as it evaluates (`web-streams-polyfill` `AbortController`,
    // `object-inspect` `WeakRef`, which the device's engine leaves to the shim): a chunk that
    // evaluates later finds what the probe found then.
    const chunks = await build({
      ...options,
      define: { AbortController: "undefined", WeakRef: "undefined" },
      entryPoints: Object.fromEntries(
        CHUNKS.map((name) => [
          `shim/${name}`,
          path.join(path.dirname(this.root), "chunks", `${name}${path.extname(this.root)}`),
        ]),
      ),
    });
    for (const file of [...app.outputFiles, ...shim.outputFiles, ...chunks.outputFiles]) {
      await mkdir(path.dirname(file.path), { recursive: true });
      await writeFile(file.path, file.contents);
      files.push(path.relative(out, file.path));
    }
    await writeFile(path.join(out, DEVICE_ENTRY), this.entry);
    files.push(DEVICE_ENTRY);
    return files;
  }
}

/** The order Convex's CLI walks a functions directory in (`fs.ts` `consistentPathSort`). */
function convex(a: string, b: string): number {
  const left = a.split(path.sep);
  const right = b.split(path.sep);
  for (let at = 0; at < Math.min(left.length, right.length); at += 1) {
    const x = left[at] ?? "";
    const y = right[at] ?? "";
    if (x === y) continue;
    for (let i = 0; i < Math.min(x.length, y.length); i += 1) {
      if (x.charCodeAt(i) !== y.charCodeAt(i)) return x.charCodeAt(i) - y.charCodeAt(i);
    }
    return x.length - y.length;
  }
  return left.length - right.length;
}

/** `async_hooks` as Convex's runtime defines it: its globals (`debugBundle.ts` `nodeShimsPlugin`). */
const SHIMS: Plugin = {
  name: "convex-embedded-shims",
  setup(bundler) {
    bundler.onResolve({ filter: /^(node:)?async_hooks$/ }, (args) => ({
      path: args.path,
      namespace: "async-hooks-shim",
    }));
    bundler.onLoad({ filter: /.*/, namespace: "async-hooks-shim" }, () => ({
      contents: `
            export const AsyncLocalStorage = globalThis.AsyncLocalStorage;
            export const AsyncResource = globalThis.AsyncResource;
            export default { AsyncLocalStorage, AsyncResource };
          `,
      loader: "js",
    }));
  },
};

/** Records each `.wasm` import, left unresolved, for `write` to refuse after the build. */
function refuseWasm(imports: string[]): Plugin {
  return {
    name: "convex-embedded-wasm",
    setup(bundler) {
      bundler.onResolve({ filter: /\.wasm$/ }, (args) => {
        imports.push(args.path);
        return { path: args.path, external: true };
      });
    },
  };
}

/**
 * Whether a bundled module reads the `WebAssembly` global. Its identifiers are already minified,
 * so a binding of that name is a global's: every `WebAssembly` identifier but a property's name
 * is a read.
 */
function readsWebAssembly(file: string, source: string): boolean {
  if (!source.includes("WebAssembly")) return false;
  const pending: Array<[unknown, string]> = [[parseSync(file, source).program, ""]];
  for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
    const [node, key] = next;
    if (node === null || typeof node !== "object") continue;
    if (Array.isArray(node)) {
      for (const child of node) pending.push([child, key]);
      continue;
    }
    const fields = Object.entries(node);
    const named = fields.some(([field, value]) => field === "name" && value === "WebAssembly");
    const type = fields.some(([field, value]) => field === "type" && value === "Identifier");
    if (named && type && key !== "key" && key !== "property") return true;
    const computed = fields.some(([field, value]) => field === "computed" && value === true);
    for (const [field, value] of fields) {
      pending.push([value, computed && (field === "key" || field === "property") ? "" : field]);
    }
  }
  return false;
}
