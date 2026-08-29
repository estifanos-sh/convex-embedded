/**
 * Vite and Vite+ adapter for embedded Convex browser builds.
 *
 * @remarks
 * The adapter registers generated Convex virtual modules and configures the
 * cross-origin isolation headers required by the browser WASM storage backend.
 *
 * @example
 * ```ts
 * import { defineConfig } from "vite";
 * import convexEmbedded from "@estifanos-sh/convex-embedded/vite";
 * import schema from "./convex/schema";
 *
 * export default defineConfig({
 *   plugins: [convexEmbedded({ schema })],
 * });
 * ```
 *
 * @packageDocumentation
 */
import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";

export type { ConvexEmbeddedPluginOptions };

type VitePlugin = {
  config?: () => Record<string, unknown>;
  enforce?: "pre";
  load?: (id: string) => null | string;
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
 * Vite/Vite+ adapter for embedded Convex module discovery.
 *
 * @param options - Embedded schema plus optional Convex paths and disable flag.
 * @returns Vite plugins/config entries for the main build and worker build.
 *
 * @public
 */
export function convexEmbedded(options: ConvexEmbeddedPluginOptions): VitePlugin[] {
  return [
    convexEmbeddedViteConfig(options),
    convexEmbeddedUnplugin.vite(options) as unknown as VitePlugin,
    convexEmbeddedCrdtWasm(),
  ];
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
          plugins: () => [convexEmbeddedUnplugin.vite(options), convexEmbeddedCrdtWasm()],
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

const CRDT_ARTIFACT = /[/\\]component[/\\]crdt[/\\][^/\\]+\.wasm$/;

/**
 * The CRDT verifiers import their artifact through the ESM WebAssembly module integration, which
 * the Convex runtime resolves natively and Vite refuses. Compile the artifact from an emitted asset
 * URL instead, keeping one hashed `.wasm` per verifier so the dynamic imports stay code-split.
 */
function convexEmbeddedCrdtWasm(): VitePlugin {
  return {
    name: "convex-embedded:crdt-wasm",
    enforce: "pre",
    load(id) {
      if (id.includes("?") || !CRDT_ARTIFACT.test(id)) return null;
      return `import artifact from ${JSON.stringify(`${id}?url`)};

export default await compileArtifact();

async function compileArtifact() {
  if (typeof WebAssembly.compileStreaming === "function") {
    const streamed = await WebAssembly.compileStreaming(fetch(artifact)).catch(() => null);
    if (streamed) return streamed;
  }
  return await WebAssembly.compile(await (await fetch(artifact)).arrayBuffer());
}
`;
    },
  };
}

function crossOriginIsolationHeaders(): Record<string, string> {
  return {
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cross-Origin-Opener-Policy": "same-origin",
    // `require-corp` also gates same-origin subresources, and the storage runtime loads its pthread
    // worker through one. Without this the nested worker is refused and the store wedges on wal-write.
    "Cross-Origin-Resource-Policy": "same-origin",
  };
}
