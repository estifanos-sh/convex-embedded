import { compare } from "../lib/compare";
import { mkdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";

import { build, type BuildOptions, type Plugin } from "esbuild";
import { parseSync } from "oxc-parser";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Wasm } from "../../../../docs/spec/runtime/globals.yaml";
import type { Embedded } from "../../../../docs/spec/errors/names.yaml";
import type { Bundled, Counted, Entries } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Device as Trimmed, Pack } from "../../../../docs/engineering/size.yaml";

/** {@link Bundled} {@link Counted} */
export interface Hosted {
  functions: Record<string, "query" | "mutation" | "action">;
  contexts: Record<string, number>;
}

/** {@link Bundled} */
export const DEVICE_ENTRY = "entry.js";
/** {@link Bundled} */
const SHIM = "shim/root";
/** {@link Bundled} {@link Embedded} */
const ERRORS = "errors";
/** {@link Bundled} */
const CHUNKS = ["streams", "inspect"];
const APP = "app";

// docs/engineering/size.yaml, Pack
/** {@link Bundled} {@link Pack} {@link Wasm} */
export class Device {
  /** {@link Bundled} */
  private readonly root: string;
  /** {@link Bundled} */
  private readonly dir: string;
  /** {@link Bundled} */
  private readonly modules: Record<string, string>;
  /** {@link Bundled} {@link Trimmed} */
  private readonly plugins: Plugin[];
  /** {@link Bundled} */
  private readonly hosted: Hosted;

  // docs/spec/runtime/bundler.yaml, Stripped
  constructor(
    root: string,
    dir: string,
    modules: Record<string, string>,
    plugins: Plugin[] = [],
    hosted: Hosted = { functions: {}, contexts: {} },
  ) {
    this.root = root;
    this.dir = dir;
    this.modules = modules;
    this.plugins = plugins;
    this.hosted = hosted;
  }

  /** {@link Bundled} */
  get entry(): string {
    const registry = Object.keys(this.modules)
      .sort()
      .map((id) => {
        return `  ${JSON.stringify(id)}: ${JSON.stringify(`${this.#placed(this.modules[id] ?? "")}.js`)},`;
      });
    const { functions, contexts } = this.hosted;
    const hosted = {
      functions: Object.fromEntries(Object.entries(functions).sort(([a], [b]) => compare(a, b))),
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

  /** {@link Bundled} */
  #placed(module: string): string {
    const file = path.relative(this.dir, module).split(path.sep).join("/");
    return `${APP}/${file.replace(/\.[^./]+$/, "")}`;
  }

  /** {@link Bundled} */
  #chunk(name: string): { in: string; out: string } {
    const file = `${name}${path.extname(this.root)}`;
    return { in: path.join(path.dirname(this.root), "chunks", file), out: `shim/${name}` };
  }

  /** {@link Bundled} */
  async write(out: string): Promise<string[]> {
    await rm(out, { force: true, recursive: true });
    await mkdir(out, { recursive: true });
    const files: string[] = [];
    const wasm: string[] = [];
    // docs/spec/runtime/bundler.yaml, Bundled
    const app = await build({
      entryPoints: [
        ...Object.values(this.modules)
          .sort(convex)
          .map((module) => ({ in: module, out: this.#placed(module) })),
        this.#chunk(ERRORS),
      ],
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      jsx: "automatic",
      absWorkingDir: this.dir,
      outdir: out,
      conditions: ["convex", "module"],
      plugins: [SHIMS, ...this.plugins, refuseWasm(wasm)],
      write: false,
      splitting: true,
      chunkNames: path.join(APP, "_deps", "[hash]"),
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
      absWorkingDir: this.dir,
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
    // docs/spec/runtime/bundler.yaml, Bundled
    const chunks = await build({
      ...options,
      define: {
        AbortController: "undefined",
        WeakRef: "undefined",
        globalThis: "undefined",
        self: "undefined",
        global: "undefined",
      },
      entryPoints: CHUNKS.map((name) => this.#chunk(name)),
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

/** {@link Entries} */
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

/** {@link Bundled} */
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

/** {@link Bundled} {@link Wasm} */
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

/** {@link Bundled} {@link Wasm} */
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
