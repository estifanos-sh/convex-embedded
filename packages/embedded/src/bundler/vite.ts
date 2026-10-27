import type { UnpluginOptions } from "unplugin";

import type { ShellWorker } from "./shell";
import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";

export type { ConvexEmbeddedPluginOptions };

const PACKAGE = "@estifanos-sh/convex-embedded";
/** The package's entries that import the plugin's virtual modules, which Node cannot load. */
const VIRTUAL_IMPORTERS = new Set([`${PACKAGE}/browser`, `${PACKAGE}/native`]);

/**
 * A Vite plugin as the package declares it: a subset of Vite's `Plugin`, so an app's config
 * takes it whichever copy of Vite its types come from.
 */
type VitePlugin = { name: string };

/** Vite's plugin type, as unplugin names it, for the hooks the plugins define. */
type Plugin = NonNullable<UnpluginOptions["vite"]> & VitePlugin;

/**
 * Creates the Vite plugins required by an embedded browser application: they write the generated
 * files beside the schema, compile the device pack, bundle the store's worker and, in a build,
 * emit the app-shell service worker the client registers. See `/platform/browser`.
 *
 * @param options Overrides of what the plugin finds from Vite's root: the functions directory
 * `convex.json` names (default `convex/`), its `schema.ts`, and `local/` beside it when it exists.
 * @returns Vite plugins for generation and worker resolution.
 * @remarks
 * Install the returned array in the main Vite config; the config plugin hands the same graph
 * plugin to any worker graph Vite creates for the client runtime, so both share one scan.
 * @example
 * ```ts
 * export default defineConfig({
 *   plugins: [convexEmbedded()],
 * });
 * ```
 */
export function convexEmbedded(options?: ConvexEmbeddedPluginOptions): VitePlugin[] {
  // unplugin's Vite output is a Vite plugin; it declares its own copy of the plugin type.
  const plugin = convexEmbeddedUnplugin.vite(options) as Plugin & {
    api: { shell: ShellWorker };
  };
  const { shell: worker } = plugin.api;
  // Writes the shell from the files on disk once the build has ended: at the end of the app's
  // build, or as the bundle closes in Vite's single-environment `build()`, which runs no
  // `buildApp`.
  const shell: Plugin = {
    name: "convex-embedded:shell",
    enforce: "post",
    // One instance for every environment: the bundle's close asks the app build's own shell.
    sharedDuringBuild: true,
    // Vite runs `post` `buildApp` hooks in plugin order and has no hook after them, and a
    // framework's prerender is one (TanStack Start's). The shell moves its hook last in the order
    // Vite computes once and keeps, so a page a later hook writes is listed wherever the app lists
    // this plugin; the plugin list itself stays as listed, which Vite matches environments'
    // shared plugins against.
    configResolved(config) {
      const sorted = config.getSortedPlugins("buildApp");
      const at = sorted.findIndex((plugin) => plugin === shell);
      if (at !== -1) sorted.push(...sorted.splice(at, 1));
    },
    writeBundle() {
      worker.wrote();
    },
    async closeBundle() {
      await worker.close(this.environment.config);
    },
    buildApp: { order: "post", handler: (builder) => worker.vite(builder) },
  };
  const config: Plugin = {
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
  };
  return [config, plugin, shell];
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
