import type { UnpluginOptions } from "unplugin";

import type { ShellWorker } from "./shell";
import { convexEmbeddedUnplugin } from "./unplugin";
import type { ConvexEmbeddedPluginOptions } from "./unplugin";
import type { Configured, Declared, Found } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Emitted } from "../../../../docs/spec/runtime/shell.yaml";

export type { ConvexEmbeddedPluginOptions };

const PACKAGE = "@estifanos-sh/convex-embedded";
/** {@link Configured} */
const VIRTUAL_IMPORTERS = new Set([`${PACKAGE}/browser`, `${PACKAGE}/native`]);

/** {@link Declared} */
type VitePlugin = { name: string };

/** {@link Declared} */
type Plugin = NonNullable<UnpluginOptions["vite"]> & VitePlugin;

/** {@link Configured} {@link Found} {@link Emitted} */
export function convexEmbedded(options?: ConvexEmbeddedPluginOptions): VitePlugin[] {
  // docs/spec/runtime/bundler.yaml, Declared
  const plugin = convexEmbeddedUnplugin.vite(options) as Plugin & {
    api: { shell: ShellWorker };
  };
  const { shell: worker } = plugin.api;
  // docs/spec/runtime/bundler.yaml, Precached
  const shell: Plugin = {
    name: "convex-embedded:shell",
    enforce: "post",
    // docs/spec/runtime/bundler.yaml, Precached
    sharedDuringBuild: true,
    // docs/spec/runtime/bundler.yaml, Precached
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
      // docs/spec/runtime/bundler.yaml, Configured
      const output =
        this.meta?.rolldownVersion === undefined
          ? { rollupOptions: { output: { inlineDynamicImports: true } } }
          : { rolldownOptions: { output: { codeSplitting: false } } };
      return {
        optimizeDeps: {
          exclude: [PACKAGE, `${PACKAGE}/browser`],
          // docs/spec/runtime/bundler.yaml, Configured
          include: ["convex", "convex/server", "convex/values"].map((id) => `${PACKAGE} > ${id}`),
        },
        // docs/spec/runtime/bundler.yaml, Configured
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

/** {@link Configured} */
function entries(): string[] {
  // docs/spec/runtime/bundler.yaml, Stripped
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
