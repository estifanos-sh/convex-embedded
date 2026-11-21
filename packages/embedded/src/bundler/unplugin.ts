import { createUnplugin, type UnpluginInstance } from "unplugin";

import type { EmbeddedSchema } from "../schema/define";
import type { Layout } from "./application";
import { Executable, type BunBuild } from "./executable";
import { Plugin, type Host } from "./plugin";
import { Shell } from "../browser/shell";
import { Virtual, VIRTUAL_IDENTITY_MODULE_ID, VIRTUAL_MODULE_ID } from "./virtual";

/** What Rollup or Rolldown hands `generateBundle`: every chunk and asset it will write. */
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
  /**
   * The default export of `convex/schema.ts`, from `defineEmbeddedSchema`.
   *
   * @defaultValue The schema the plugin evaluates from the functions directory's `schema.ts`,
   * again whenever it changes.
   */
  schema?: EmbeddedSchema;
  /** How the device pack is built. */
  pack?: {
    /**
     * The developer's Ed25519 private key as PKCS #8 PEM, read from an environment variable in
     * CI. The pack's manifest is signed with it, and its public half is written into the
     * application's code: the key a device verifies every pack it installs under before any of
     * it runs. An application built without one installs its pack unverified.
     */
    signingKey?: string;
  };
  /** How the application's devices reach each other in a session. */
  peers?: {
    /**
     * The iroh relay URLs (https://...) this application's devices link through when no LAN path
     * exists, written into the application's generated code the deployment runs and handed to every
     * device with the directory. None listed: a session links on the local network only.
     */
    relays?: readonly string[];
  };
}

/** Bundler adapter methods supported by {@link convexEmbeddedUnplugin}. */
export type ConvexEmbeddedUnplugin = Pick<
  UnpluginInstance<ConvexEmbeddedPluginOptions | undefined>,
  "bun" | "esbuild" | "rollup" | "rolldown" | "rspack" | "vite" | "webpack"
>;

const unplugin = createUnplugin((options: ConvexEmbeddedPluginOptions | undefined, meta) => {
  const name = "convex-embedded";
  const { pack, peers, ...input } = options ?? {};
  const plugin = new Plugin(input, process.cwd(), pack?.signingKey, peers?.relays);
  const { shell } = plugin;
  const executable = new Executable(plugin);
  const open = () => {
    plugin.open().catch(() => {});
  };
  // Post order: an HTML plugin writes its page in its own `generateBundle`, and the precache must
  // name it.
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

    // Bun 1.4 panics compiling an executable when an `onLoad` filter matches a `.node` addon, and
    // unplugin's Bun adapter registers this hook for every file; Bun's own hook below loads the
    // plugin's modules alone.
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
      // Before any environment builds, so no bundle's close writes a shell the app's end writes.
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

/**
 * Bundler adapters that generate the embedded registry and identity modules, and write the
 * checked-in generated files in `convex/_embedded/`; commit them and never edit them. The
 * adapter finds the application as Convex's CLI does from the bundler's root: the functions
 * directory `convex.json` names (default `convex/`), its `schema.ts`, and the device-only
 * functions under `local/` beside it when it exists; each option overrides what it finds. It reads
 * `convex/_generated`, so the first `convex dev --once` comes before the first build. A build of
 * an application it cannot compile for the device throws `EMBEDDED_DEFINITION`.
 *
 * @returns The adapter for Vite, Rollup, Rolldown, Webpack, Rspack, esbuild, or `Bun.build`; a
 * `Bun.build` that compiles an executable also embeds the store's worker thread and the
 * application it loads.
 */
export const convexEmbeddedUnplugin: ConvexEmbeddedUnplugin = unplugin;

export default convexEmbeddedUnplugin;
