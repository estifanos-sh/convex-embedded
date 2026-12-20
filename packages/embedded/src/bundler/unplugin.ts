import { createUnplugin, type UnpluginInstance } from "unplugin";

import type { EmbeddedSchema } from "../schema/define";
import type { Layout } from "./application";
import { Executable, type BunBuild } from "./executable";
import { Plugin, type Host } from "./plugin";
import { Shell } from "../browser/shell";
import { Virtual, VIRTUAL_IDENTITY_MODULE_ID, VIRTUAL_MODULE_ID } from "./virtual";
import type {
  Carried,
  Compiled,
  Configured,
  Found,
  Precached,
  Reopened,
  Written,
} from "../../../../docs/spec/runtime/bundler.yaml";
import type { Signed, Trusted, Unsigned } from "../../../../docs/spec/runtime/pack/signature.yaml";

/** {@link Precached} */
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

/** {@link Found} {@link Configured} */
export interface ConvexEmbeddedPluginOptions extends Layout {
  /** {@link Found} */
  root?: string;
  /** {@link Found} {@link Reopened} */
  schema?: EmbeddedSchema;
  /** {@link Compiled} */
  pack?: {
    /** {@link Signed} {@link Trusted} {@link Unsigned} */
    signingKey?: string;
  };
}

/** {@link Found} */
export type ConvexEmbeddedUnplugin = Pick<
  UnpluginInstance<ConvexEmbeddedPluginOptions | undefined>,
  "bun" | "esbuild" | "rollup" | "rolldown" | "rspack" | "vite" | "webpack"
>;

function build(handed?: Plugin): UnpluginInstance<ConvexEmbeddedPluginOptions | undefined, false> {
  return createUnplugin((options: ConvexEmbeddedPluginOptions | undefined, meta) => {
    const name = "convex-embedded";
    const { pack, ...input } = options ?? {};
    const plugin = handed ?? new Plugin(input, process.cwd(), pack?.signingKey);
    const { shell } = plugin;
    const executable = new Executable(plugin);
    const open = () => {
      plugin.open().catch(() => {});
    };
    // docs/spec/runtime/bundler.yaml, Precached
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

      // docs/spec/runtime/bundler.yaml, Carried
      load:
        meta.framework === "bun"
          ? undefined
          : function (this: Host, id: string) {
              return plugin.load(id, this);
            },

      vite: {
        configResolved(config) {
          plugin.configure(config.root);
          const dev = config.command === "serve" || Boolean(config.build.watch);
          if (dev) shell.off();
          else shell.configure(config.base);
        },
        // docs/spec/runtime/bundler.yaml, Precached
        buildApp: { order: "pre" as const, handler: async () => shell.start() },
        api: { shell },
        configureServer(server) {
          server.watcher.add(plugin.application.convexDir);
          for (const dir of plugin.application.localDirs) server.watcher.add(dir);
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
        plugin.configure(compiler.context || plugin.application.root);
        // docs/spec/runtime/bundler.yaml, Configured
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
        plugin.configure(compiler.context || plugin.application.root);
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

      bun: {
        async setup(build: BunBuild) {
          build.onLoad({ filter: /.*/, namespace: name }, async ({ path }) => {
            const contents = await plugin.load(path);
            return contents === null ? undefined : { contents, loader: "js" };
          });
          await executable.bun(build);
        },
      },
    };
  });
}

export function viteUnplugin(options?: ConvexEmbeddedPluginOptions): {
  plugin: ReturnType<UnpluginInstance<ConvexEmbeddedPluginOptions | undefined, false>["vite"]>;
  worker: Plugin["shell"];
} {
  const { pack, ...input } = options ?? {};
  const state = new Plugin(input, process.cwd(), pack?.signingKey);
  return { plugin: build(state).vite(options), worker: state.shell };
}

/** {@link Found} {@link Written} {@link Carried} */
export const convexEmbeddedUnplugin: ConvexEmbeddedUnplugin = build();

export default convexEmbeddedUnplugin;
