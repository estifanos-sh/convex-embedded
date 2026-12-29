/**
 * `sweep bundled`: what each hosted function of the notes demo loads (docs/spec/runtime/limits/
 * transactions.yaml, Overhead; principles.Cost). Each module of `demos/notes/convex` registering
 * a replicated function, which a hosted call of any of them evaluates whole (`pages.ts` for
 * `pages:editTitle`), bundled as the Convex CLI bundles a function module
 * (convex `bundler/debugBundle.ts`, `innerEsbuild`) with the package's exports built from `src`
 * ({@link EXPORTS}). Its bytes are reported, never gated (docs/engineering/shape.yaml, Gates),
 * whole and by the package's directories; the sweep runs from the package's directory, as
 * `bench/run.ts` runs it.
 */
import { build, type Plugin } from "esbuild";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

import { EXPORTS } from "./exports";

const PACKAGE = "@estifanos-sh/convex-embedded";
const DEMO = "../../demos/notes/convex";

export class Bundled {
  /** The demo's modules that register a replicated function, by file name. */
  static modules(this: void): string[] {
    return readdirSync(resolve(DEMO))
      .filter(
        (name) =>
          name.endsWith(".ts") &&
          /\breplicated\.\w+\(/.test(readFileSync(resolve(DEMO, name), "utf8")),
      )
      .sort();
  }

  /** `module`'s bytes, whole, by where each input lives and by input file, largest first. */
  static async measure(
    this: void,
    module: string,
  ): Promise<{ bytes: number; by: [string, number][]; files: [string, number][] }> {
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
      entryPoints: [resolve(join(DEMO, module))],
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
    const inputs = Object.entries(output?.inputs ?? {});
    for (const [path, { bytesInOutput }] of inputs) {
      const place = path.startsWith("src/")
        ? dirname(path)
        : path.includes("node_modules")
          ? "dependencies"
          : "the demo";
      by.set(place, (by.get(place) ?? 0) + bytesInOutput);
    }
    return {
      bytes: output?.bytes ?? 0,
      by: [...by].sort(([, a], [, b]) => b - a),
      files: inputs
        .map(([path, { bytesInOutput }]): [string, number] => [
          path.replace(/^.*\/node_modules\//, ""),
          bytesInOutput,
        ])
        .sort(([, a], [, b]) => b - a),
    };
  }
}
