import { EmbeddedDefinitionError } from "../lib/error";
import { createUnplugin, type UnpluginInstance } from "unplugin";

import type { EmbeddedSchema } from "../schema/define";
import { Plugin, type Host, type Layout } from "./plugin";
import { VIRTUAL_IDENTITY_MODULE_ID, VIRTUAL_MODULE_ID } from "./virtual";

/**
 * Build-tool settings for generating and serving the embedded application graph.
 *
 * @remarks
 * Each plugin instance scans the project once per configured root; the Vite adapter hands one
 * instance to both the application and worker graphs so they share that scan.
 */
export interface ConvexEmbeddedPluginOptions extends Layout {
  /** Leaves the host bundler unchanged. */
  disabled?: boolean;

  /** Placement-aware Convex schema used to generate the device graph. */
  schema: EmbeddedSchema;
}

/** Bundler adapter methods supported by {@link convexEmbeddedUnplugin}. */
export type ConvexEmbeddedUnplugin = Pick<
  UnpluginInstance<ConvexEmbeddedPluginOptions>,
  "esbuild" | "rollup" | "rolldown" | "rspack" | "vite" | "webpack"
>;

const unplugin = createUnplugin((options: ConvexEmbeddedPluginOptions) => {
  if (options?.schema === undefined) {
    throw new EmbeddedDefinitionError(
      "convexEmbedded requires the schema option so its generated contract is current",
    );
  }
  const name = "convex-embedded";
  if (options.disabled) return { name };
  const plugin = new Plugin(options.schema, options);

  return {
    name,
    enforce: "pre" as const,

    buildStart() {
      plugin.open().catch(() => {});
    },

    resolveId(id, importer) {
      return plugin.resolve(id, importer);
    },

    load(this: Host, id) {
      return plugin.load(id, this);
    },

    vite: {
      configResolved(config) {
        plugin.configure(config.root);
      },
      configureServer(server) {
        server.watcher.add(plugin.project.convexDir);
        for (const dir of plugin.project.localDirs) server.watcher.add(dir);
      },
      handleHotUpdate(ctx) {
        if (!plugin.invalidate(ctx.file)) return;
        const invalidated = [VIRTUAL_MODULE_ID, VIRTUAL_IDENTITY_MODULE_ID]
          .map((id) => ctx.server.moduleGraph.getModuleById(`\0${id}`))
          .filter((module) => module !== undefined);
        for (const module of invalidated) ctx.server.moduleGraph.invalidateModule(module);
        return invalidated.length ? [...ctx.modules, ...invalidated] : undefined;
      },
    },

    webpack(compiler) {
      plugin.configure(compiler.context || plugin.project.root);
    },

    rspack(compiler) {
      plugin.configure(compiler.context || plugin.project.root);
    },
  };
});

/**
 * Bundler adapters that generate the embedded registry and identity modules.
 *
 * @returns The adapter for Vite, Rollup, Rolldown, Webpack, Rspack, or esbuild.
 */
export const convexEmbeddedUnplugin: ConvexEmbeddedUnplugin = unplugin;

export default convexEmbeddedUnplugin;
