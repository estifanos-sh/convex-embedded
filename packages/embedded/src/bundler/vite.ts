import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";

export type { ConvexEmbeddedPluginOptions };

type VitePlugin = {
  config?: () => Record<string, unknown>;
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
 * Creates the Vite plugins required by an embedded browser application.
 *
 * @param options Embedded schema and source-location settings.
 * @returns Vite plugins for generation, worker resolution, and cross-origin isolation headers.
 * @remarks
 * Install the returned array in both the main Vite config and any worker graph
 * Vite creates for the client runtime.
 */
export function convexEmbedded(options: ConvexEmbeddedPluginOptions): VitePlugin[] {
  if (options.disabled) return [];
  // unplugin's Vite output is a Vite plugin; it declares its own copy of the plugin type.
  const plugin: VitePlugin = convexEmbeddedUnplugin.vite(options) as VitePlugin;
  return [convexEmbeddedViteConfig(options), plugin];
}

export default convexEmbedded;

function convexEmbeddedViteConfig(options: ConvexEmbeddedPluginOptions): VitePlugin {
  return {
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
      return {
        optimizeDeps: {
          exclude: ["@estifanos-sh/convex-embedded", "@estifanos-sh/convex-embedded/browser"],
          include: ["@napi-rs/wasm-runtime", "convex", "convex/server", "convex/values"],
        },
        worker: {
          plugins: () => [convexEmbeddedUnplugin.vite(options)],
        },
        server: {
          headers: crossOriginIsolationHeaders(),
        },
        preview: {
          headers: crossOriginIsolationHeaders(),
        },
      };
    },
  };
}

function crossOriginIsolationHeaders(): Record<string, string> {
  return {
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Resource-Policy": "same-origin",
  };
}
