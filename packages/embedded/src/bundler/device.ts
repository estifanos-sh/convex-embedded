import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import path from "node:path";

import { build, type Plugin } from "esbuild";

/** The pack's entry module, which the engine evaluates first. */
export const DEVICE_ENTRY = "entry.js";
/** Where in a pack the shim's bundle sits beside the application's. */
const SHIM = "shim.js";
const APP = "app";

/**
 * The bundler's device output: an application's device functions and the shim
 * (`src/device`) as the ES modules a pack holds, which the pack compiler (`crates/script`,
 * `pack`) turns into QuickJS bytecode. The entry imports the shim first, so the globals Convex's
 * runtime defines exist before any application module evaluates, then every function module, and
 * registers each under its Convex module id.
 *
 * The application is bundled as Convex's CLI bundles it for its runtime (convex 1.47,
 * `src/bundler/index.ts` `entryPoints` and `bundle`, `debugBundle.ts` `innerEsbuild`, `wasm.ts`):
 * by the esbuild the convex package pins, its modules the entry points in the CLI's order, ES
 * modules split into `_deps` chunks, `esnext`, the `convex` and `module` conditions, minified
 * syntax and identifiers with names kept, `process.env.NODE_ENV` defined as `"production"`,
 * `async_hooks` read from the globals, and a `.wasm` import a `WebAssembly.Module` of its bytes.
 * Its modules are then the bytes Convex deploys: a function's text, a callee's printed name and
 * every name an error carries are the same in both runtimes. The shim is bundled apart, so it
 * never changes them.
 */
export class Device {
  /** The shim's root module (`src/device/root.ts`). */
  private readonly root: string;
  /** The application's functions directory, the base of its module ids. */
  private readonly dir: string;
  /** Each function module's Convex module id and its source file. */
  private readonly modules: Record<string, string>;
  /** Further resolution the application's build needs (the embedded graph's server entry). */
  private readonly plugins: Plugin[];

  // Plain fields, not parameter properties: the repository's scripts load this module with
  // Node's type stripping, which erases types but transforms nothing.
  constructor(root: string, dir: string, modules: Record<string, string>, plugins: Plugin[] = []) {
    this.root = root;
    this.dir = dir;
    this.modules = modules;
    this.plugins = plugins;
  }

  /** The entry module's source: the shim, then each module, registered by its id. */
  get entry(): string {
    const ids = Object.keys(this.modules).sort();
    const imports = ids.map((id, at) => {
      const file = path
        .relative(this.dir, this.modules[id] ?? "")
        .split(path.sep)
        .join("/");
      const output = `./${APP}/${file.replace(/\.[^./]+$/, "")}.js`;
      return `import * as m${at} from ${JSON.stringify(output)};`;
    });
    const registry = ids.map((id, at) => `  ${JSON.stringify(id)}: m${at},`);
    return [
      `import { device } from ${JSON.stringify(`./${SHIM}`)};`,
      ...imports,
      "device.start({",
      ...registry,
      "});",
      "",
    ].join("\n");
  }

  /** Bundles the device output into `out`, one `.js` file a module, entered at `entry.js`. */
  async write(out: string): Promise<string[]> {
    await rm(out, { force: true, recursive: true });
    await mkdir(out, { recursive: true });
    const files: string[] = [];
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
      plugins: [SHIMS, ...this.plugins, WASM],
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
    const shim = await build({
      entryPoints: { shim: this.root },
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      outdir: out,
      write: false,
      logLevel: "warning",
    });
    for (const file of [...app.outputFiles, ...shim.outputFiles]) {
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

/** A `.wasm` import as a `WebAssembly.Module` of its bytes (`wasm.ts` `wasmPlugin`). */
const WASM: Plugin = {
  name: "convex-embedded-wasm",
  setup(bundler) {
    bundler.onResolve({ filter: /\.wasm$/ }, (args) => {
      if (args.namespace === "wasm-stub") return { path: args.path, namespace: "wasm-binary" };
      if (args.resolveDir === "") return undefined;
      return {
        path: path.isAbsolute(args.path) ? args.path : path.join(args.resolveDir, args.path),
        namespace: "wasm-stub",
      };
    });
    bundler.onLoad({ filter: /.*/, namespace: "wasm-stub" }, (args) => ({
      contents: `import wasm from ${JSON.stringify(args.path)}
          export default new WebAssembly.Module(wasm)`,
    }));
    bundler.onLoad({ filter: /.*/, namespace: "wasm-binary" }, async (args) => ({
      contents: await readFile(args.path),
      loader: "binary",
    }));
  },
};
