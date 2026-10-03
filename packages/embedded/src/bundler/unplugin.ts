import { EmbeddedDefinitionError } from "../lib/error";
import { createUnplugin, type UnpluginInstance } from "unplugin";

import type { EmbeddedSchema } from "../schema/define";
import { Plugin, type Host, type Layout } from "./plugin";
import { Shell } from "../browser/shell";
import { Virtual, VIRTUAL_IDENTITY_MODULE_ID, VIRTUAL_MODULE_ID } from "./virtual";

/** What a Rollup-family bundler hands `generateBundle`: every chunk and asset it will write. */
type OutputBundle = Record<
  string,
  { fileName: string } & (
    | { type: "chunk"; code: string }
    | { type: "asset"; source: string | Uint8Array }
  )
>;

interface EmitContext {
  emitFile(file: { fileName: string; source: string; type: "asset" }): string;
}

/**
 * Build-tool settings for generating and serving the embedded application graph.
 *
 * @remarks
 * Each plugin instance scans the project once per configured root; the Vite adapter hands one
 * instance to both the application and worker graphs so they share that scan.
 */
export interface ConvexEmbeddedPluginOptions extends Layout {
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
  const plugin = new Plugin(options.schema, options);
  const { shell } = plugin;
  const open = () => {
    plugin.open().catch(() => {});
  };
  // Post order: Vite writes the HTML entry and each worker's own output in its own
  // `generateBundle`, and the precache must name them.
  const generateBundle = {
    order: "post" as const,
    handler(this: EmitContext, _options: unknown, bundle: OutputBundle) {
      if (!shell.on) return;
      const files = Object.values(bundle).map((file) => ({
        bytes: file.type === "chunk" ? file.code : file.source,
        path: file.fileName,
      }));
      this.emitFile({ fileName: Shell.FILE, source: shell.render(files), type: "asset" });
    },
  };
  const rollup = {
    buildStart(this: { meta: { watchMode: boolean } }) {
      if (this.meta.watchMode) shell.off();
      open();
    },
    generateBundle,
  };

  return {
    name,
    enforce: "pre" as const,

    buildStart: open,

    resolveId(id, importer) {
      return plugin.resolve(id, importer);
    },

    load(this: Host, id) {
      return plugin.load(id, this);
    },

    vite: {
      configResolved(config) {
        plugin.configure(config.root);
        const dev = config.command === "serve" || Boolean(config.build.watch);
        if (dev) shell.off();
        else shell.configure(config.base);
      },
      generateBundle,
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

    rollup,
    rolldown: rollup,

    webpack(compiler) {
      plugin.configure(compiler.context || plugin.project.root);
      // webpack reads a `virtual:` request as a URI scheme before any resolver sees it: a source
      // id names its real file, and every other id is read from the plugin.
      compiler.hooks.compilation.tap(name, (compilation, { normalModuleFactory }) => {
        normalModuleFactory.hooks.resolveForScheme.for("virtual").tap(name, (resource) => {
          const file = Virtual.source.decode(resource.resource);
          if (file !== undefined) {
            resource.path = file;
            resource.resource = file;
          }
          return true;
        });
        compiler.webpack.NormalModule.getCompilationHooks(compilation)
          .readResourceForScheme.for("virtual")
          .tapPromise(name, async (resource) => (await plugin.load(`\0${resource}`)) ?? "");
      });
      shell.webpack(compiler);
    },

    rspack(compiler) {
      plugin.configure(compiler.context || plugin.project.root);
      shell.rspack(compiler);
    },

    esbuild: {
      config(initial) {
        initial.metafile = true;
        shell.configure(initial.publicPath ?? "");
      },
      setup(build) {
        build.onEnd((result) => shell.esbuild(build, result));
      },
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
