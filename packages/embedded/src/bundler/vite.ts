import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";

export type { ConvexEmbeddedPluginOptions };

const PACKAGE = "@estifanos-sh/convex-embedded";
/** The package's entries that import the plugin's virtual modules, which Node cannot load. */
const VIRTUAL_IMPORTERS = new Set([`${PACKAGE}/browser`, `${PACKAGE}/native`]);

type VitePlugin = {
  buildApp?: unknown;
  config?: (this: { meta?: { rolldownVersion?: string } }) => Record<string, unknown>;
  enforce?: "pre" | "post";
  name: string;
  transformIndexHtml?: {
    handler: () => Array<{
      children: string;
      injectTo: "head-prepend";
      tag: "script";
    }>;
    order: "pre";
  };
};

/**
 * Creates the Vite plugins required by an embedded browser application: they write the generated
 * files beside the schema, compile the device pack, bundle the store's worker and, in a build,
 * emit the app-shell service worker the client registers. See `/platform/browser`.
 *
 * @param options Embedded schema and source-location settings.
 * @returns Vite plugins for generation and worker resolution.
 * @remarks
 * Install the returned array in the main Vite config; the config plugin hands the same graph
 * plugin to any worker graph Vite creates for the client runtime, so both share one scan.
 * @example
 * ```ts
 * export default defineConfig({
 *   plugins: [convexEmbedded({ schema })],
 * });
 * ```
 */
export function convexEmbedded(options: ConvexEmbeddedPluginOptions): VitePlugin[] {
  // unplugin's Vite output is a Vite plugin; it declares its own copy of the plugin type.
  const { buildApp, ...plugin }: VitePlugin = convexEmbeddedUnplugin.vite(options) as VitePlugin;
  return [
    {
      name: "convex-embedded:vite-config",
      transformIndexHtml: {
        order: "pre",
        handler: () => [
          {
            children: "window.__convexAllowFunctionsInBrowser = true;",
            injectTo: "head-prepend",
            tag: "script",
          },
        ],
      },
      config() {
        // The worker graph is one chunk: WebKit evaluates a module worker's entry again when a
        // chunk split off it imports it back, so the store would boot twice from two copies of
        // every class. Rolldown (Vite 8) and Rollup (Vite 7) spell that option differently.
        const output =
          this.meta?.rolldownVersion === undefined
            ? { rollupOptions: { output: { inlineDynamicImports: true } } }
            : { rolldownOptions: { output: { codeSplitting: false } } };
        return {
          optimizeDeps: {
            exclude: [PACKAGE, `${PACKAGE}/browser`],
            // Vite resolves a bare `include` entry against the root first, so an app file named
            // like the package (`convex.ts`) would be served in its place; an entry nested under
            // this package resolves from the package's own directory.
            include: ["convex", "convex/server", "convex/values"].map((id) => `${PACKAGE} > ${id}`),
          },
          // A server render loads an external package through Node, which cannot import a
          // `virtual:` module. Vite's `noExternal` names a package, never an entry, so the package
          // is bundled and `external`, which Vite reads first and by the exact specifier, keeps
          // every entry but the ones importing the virtual modules out of the server bundle.
          ssr: { external: entries(), noExternal: [PACKAGE] },
          worker: {
            format: "es",
            plugins: () => [plugin],
            ...output,
          },
        };
      },
    },
    plugin,
    // The shell lists the files on disk once the build has ended, so its `buildApp` runs after
    // every plugin's but a `post` plugin listed after this one: a framework's prerender is
    // `post` too (TanStack Start), and is listed before.
    { buildApp, enforce: "post", name: "convex-embedded:shell" },
  ];
}

/** The package's entries Node loads as they are, by the specifiers an application imports. */
function entries(): string[] {
  // `node:module` at run time, as `evaluate.ts` reaches it: a static import would land in the
  // package's shared runtime chunk.
  const { createRequire } = process.getBuiltinModule("node:module");
  const manifest: unknown = createRequire(import.meta.url)(`${PACKAGE}/package.json`);
  if (typeof manifest !== "object" || manifest === null || !("exports" in manifest)) return [];
  const { exports } = manifest;
  if (typeof exports !== "object" || exports === null) return [];
  return Object.keys(exports)
    .map((key) => `${PACKAGE}${key.slice(1)}`)
    .filter((id) => !VIRTUAL_IMPORTERS.has(id));
}

export default convexEmbedded;
