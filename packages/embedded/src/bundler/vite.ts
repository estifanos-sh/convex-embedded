import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";

export type { ConvexEmbeddedPluginOptions };

type VitePlugin = {
  config?: (this: { meta?: { rolldownVersion?: string } }) => Record<string, unknown>;
  generateBundle?: (this: unknown, ...args: unknown[]) => void;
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

const CROSS_ORIGIN_ISOLATION = {
  "Cross-Origin-Embedder-Policy": "require-corp",
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Resource-Policy": "same-origin",
};

/**
 * Creates the Vite plugins required by an embedded browser application.
 *
 * @param options Embedded schema and source-location settings.
 * @returns Vite plugins for generation, worker resolution, and cross-origin isolation headers.
 * @remarks
 * Install the returned array in the main Vite config; the config plugin hands the same graph
 * plugin to any worker graph Vite creates for the client runtime, so both share one scan.
 */
export function convexEmbedded(options: ConvexEmbeddedPluginOptions): VitePlugin[] {
  // unplugin's Vite output is a Vite plugin; it declares its own copy of the plugin type.
  const plugin: VitePlugin = convexEmbeddedUnplugin.vite(options) as VitePlugin;
  // A worker graph's output lands inside the app's, so only the app's emits the shell.
  const worker: VitePlugin = { ...plugin, generateBundle: undefined };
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
            exclude: ["@estifanos-sh/convex-embedded", "@estifanos-sh/convex-embedded/browser"],
            include: ["convex", "convex/server", "convex/values"],
          },
          worker: {
            format: "es",
            plugins: () => [worker],
            ...output,
          },
          server: {
            headers: CROSS_ORIGIN_ISOLATION,
          },
          preview: {
            headers: CROSS_ORIGIN_ISOLATION,
          },
        };
      },
    },
    plugin,
  ];
}

export default convexEmbedded;
