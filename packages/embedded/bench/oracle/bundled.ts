/**
 * `sweep bundled`: what a hosted function of the notes demo loads (docs/spec/runtime/limits/
 * transactions.yaml, Overhead; principles.Cost). `demos/notes/convex/pages.ts`, whose module a
 * hosted `pages:editTitle` evaluates whole, bundled as the Convex CLI bundles a function module
 * (convex `bundler/debugBundle.ts`, `innerEsbuild`) with the package's exports built from `src`
 * ({@link EXPORTS}). Its bytes are reported, never gated (AGENTS.md, Principle 8), whole and by
 * the package's directories; the sweep runs from the package's directory, as `bench/run.ts` runs it.
 */
import { build, type Plugin } from "esbuild";
import { dirname, resolve } from "node:path";

import { EXPORTS } from "./exports";

const PACKAGE = "@estifanos-sh/convex-embedded";
const MODULE = "../../demos/notes/convex/pages.ts";

export class Bundled {
  /** The module's bytes, whole and by where each input lives, largest first. */
  static async measure(this: void): Promise<{ bytes: number; by: [string, number][] }> {
    const exported = new Map(EXPORTS);
    const sources: Plugin = {
      name: "sources",
      setup(built) {
        built.onResolve({ filter: /^@estifanos-sh\/convex-embedded(\/.*)?$/ }, ({ path }) => {
          const named = path === PACKAGE ? "server" : path.slice(PACKAGE.length + 1);
          const source = exported.get(named);
          return source === undefined
            ? { errors: [{ text: `no export ${path}` }] }
            : { path: resolve("src", source) };
        });
      },
    };
    const { metafile } = await build({
      entryPoints: [resolve(MODULE)],
      bundle: true,
      platform: "browser",
      format: "esm",
      target: "esnext",
      outdir: "out",
      conditions: ["convex", "module"],
      plugins: [sources],
      write: false,
      treeShaking: true,
      minifySyntax: true,
      minifyIdentifiers: true,
      minifyWhitespace: false,
      keepNames: true,
      define: { "process.env.NODE_ENV": '"production"' },
      metafile: true,
      logLevel: "error",
    });
    const [output] = Object.values(metafile.outputs);
    const by = new Map<string, number>();
    for (const [path, { bytesInOutput }] of Object.entries(output?.inputs ?? {})) {
      const place = path.startsWith("src/")
        ? dirname(path)
        : path.includes("node_modules")
          ? "dependencies"
          : "the demo";
      by.set(place, (by.get(place) ?? 0) + bytesInOutput);
    }
    return { bytes: output?.bytes ?? 0, by: [...by].sort(([, a], [, b]) => b - a) };
  }
}
