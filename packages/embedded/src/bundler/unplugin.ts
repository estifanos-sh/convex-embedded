import path from "node:path";

import { createUnplugin, type UnpluginInstance } from "unplugin";

import {
  generateEmbedded,
  type EmbeddedBundleInput,
  type EmbeddedModuleDiagnostic,
} from "./bundle";
import { analyzeEmbeddedSchema, type ConvexEmbeddedSchema } from "../schema/define";
import {
  fromVirtualSourceId,
  fromVirtualFacadeId,
  renderEmbeddedBundle,
  renderEmbeddedIdentity,
  renderLocalShim,
  toVirtualFacadeId,
  VIRTUAL_FACADE_MODULE_PREFIX,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
  VIRTUAL_SOURCE_MODULE_PREFIX,
} from "./virtual";
import { isInside } from "./path";

/**
 * Build-tool settings for generating and serving the embedded application graph.
 *
 * @remarks
 * Reuse one options object for a bundler process so generation state and file
 * invalidation remain coordinated across its hooks.
 */
export interface ConvexEmbeddedPluginOptions extends Omit<
  EmbeddedBundleInput,
  "analysis" | "root"
> {
  /** Leaves the host bundler unchanged. */
  disabled?: boolean;

  /** Placement-aware Convex schema used to generate the device graph. */
  schema: ConvexEmbeddedSchema;
}

/** Bundler adapter methods supported by {@link convexEmbeddedUnplugin}. */
export type ConvexEmbeddedUnplugin = Pick<
  UnpluginInstance<ConvexEmbeddedPluginOptions>,
  "esbuild" | "rollup" | "rolldown" | "rspack" | "vite" | "webpack"
>;

const RESOLVED_VIRTUAL_MODULE_ID = `\0${VIRTUAL_MODULE_ID}`;
const RESOLVED_VIRTUAL_IDENTITY_MODULE_ID = `\0${VIRTUAL_IDENTITY_MODULE_ID}`;
const DEFAULT_CONVEX_DIR = "convex";
const DEFAULT_SCHEMA_PATH = "schema.ts";
const TS_EXTENSIONS = /\.(?:ts|tsx|mts|cts)$/;

interface EmbeddedGeneration {
  diagnostics: EmbeddedModuleDiagnostic[];
  files: Set<string>;
  graphHash: string;
  identity: string;
  localIds: Map<string, string>;
  localExports: Map<string, string[]>;
  registry: string;
}

interface EmbeddedProjectRoots {
  convex: string;
  local: string[];
}

const generations = new WeakMap<
  ConvexEmbeddedPluginOptions,
  {
    current?: EmbeddedGeneration;
    reported: boolean;
    root: string;
    scan?: Promise<EmbeddedGeneration>;
  }
>();

const unplugin = createUnplugin((options: ConvexEmbeddedPluginOptions) => {
  if (options?.schema === undefined) {
    throw new Error(
      "convexEmbedded requires the schema option so its generated contract is current",
    );
  }
  let shared = generations.get(options);
  if (shared === undefined) {
    shared = { reported: false, root: process.cwd() };
    generations.set(options, shared);
  }
  const state = shared;
  let roots: EmbeddedProjectRoots | undefined;

  const setRoot = (value: string): void => {
    if (state.root === value) return;
    state.root = value;
    state.current = undefined;
    state.reported = false;
    state.scan = undefined;
    roots = undefined;
  };
  const projectRoots = (): EmbeddedProjectRoots => {
    if (roots !== undefined) return roots;
    const local =
      options.local === undefined
        ? []
        : (Array.isArray(options.local) ? options.local : [options.local]).map((dir) =>
            path.resolve(state.root, dir),
          );
    roots = {
      convex: path.resolve(state.root, options.convexDir ?? DEFAULT_CONVEX_DIR),
      local,
    };
    return roots;
  };
  const generation = (): Promise<EmbeddedGeneration> => {
    state.scan ??= generateEmbedded({
      analysis: analyzeEmbeddedSchema(options.schema),
      convexDir: options.convexDir,
      generatedPath: options.generatedPath,
      local: options.local,
      root: state.root,
      schemaPath: options.schemaPath,
    }).then(({ bundle }) => {
      state.current = {
        diagnostics: bundle.diagnostics,
        files: new Set(
          [bundle.schemaPath, ...bundle.sourceFiles].map((file) => path.normalize(file)),
        ),
        graphHash: bundle.moduleGraphHash,
        identity: renderEmbeddedIdentity(bundle),
        localIds: new Map(
          Object.entries(bundle.localModules).map(([moduleId, module]) => [
            path.normalize(module.file),
            moduleId,
          ]),
        ),
        localExports: new Map(
          Object.entries(bundle.localExports).map(([moduleId, exports]) => [moduleId, exports]),
        ),
        registry: renderEmbeddedBundle(bundle),
      };
      return state.current;
    });
    return state.scan;
  };
  const withGeneration = <T>(use: (current: EmbeddedGeneration) => T): T | Promise<T> =>
    state.current === undefined ? generation().then(use) : use(state.current);

  return {
    name: "convex-embedded",
    enforce: "pre" as const,

    buildStart() {
      if (options.disabled) return;
      generation().catch(() => {});
    },

    resolveId(id, importer) {
      if (options.disabled) return null;
      if (id === VIRTUAL_MODULE_ID) return RESOLVED_VIRTUAL_MODULE_ID;
      if (id === VIRTUAL_IDENTITY_MODULE_ID) return RESOLVED_VIRTUAL_IDENTITY_MODULE_ID;
      if (id.startsWith(VIRTUAL_SOURCE_MODULE_PREFIX)) {
        const sourcePath = fromVirtualSourceId(id);
        if (sourcePath === undefined) return null;
        return withGeneration((current) => (current.files.has(sourcePath) ? sourcePath : null));
      }
      if (id.startsWith(VIRTUAL_FACADE_MODULE_PREFIX)) {
        const sourcePath = fromVirtualFacadeId(id);
        if (sourcePath === undefined) return null;
        return withGeneration((current) => (current.localIds.has(sourcePath) ? `\0${id}` : null));
      }
      if (importer !== undefined && !importer.startsWith("\0") && isRelativeOrAbsoluteImport(id)) {
        return withGeneration((current) => {
          const sourcePath = resolveLocalImport(id, importer, current.localIds);
          return sourcePath === undefined ? null : `\0${toVirtualFacadeId(sourcePath)}`;
        });
      }
      if (importer?.startsWith(`\0${VIRTUAL_FACADE_MODULE_PREFIX}`)) {
        const sourcePath = fromVirtualFacadeId(importer.slice(1));
        if (sourcePath === undefined) return null;
        return withGeneration((current) => {
          if (!current.localIds.has(sourcePath)) return null;
          return resolveDirectoryProbe(id, projectRoots(), options.schemaPath);
        });
      }
      if (
        importer !== RESOLVED_VIRTUAL_MODULE_ID &&
        importer !== RESOLVED_VIRTUAL_IDENTITY_MODULE_ID
      ) {
        return null;
      }
      return resolveDirectoryProbe(id, projectRoots(), options.schemaPath);
    },

    load(this: { addWatchFile?: (id: string) => void; warn?: (message: string) => void }, id) {
      if (options.disabled) return null;
      if (
        id !== RESOLVED_VIRTUAL_MODULE_ID &&
        id !== RESOLVED_VIRTUAL_IDENTITY_MODULE_ID &&
        !id.startsWith(`\0${VIRTUAL_FACADE_MODULE_PREFIX}`)
      ) {
        return null;
      }
      const addWatchFile = this.addWatchFile?.bind(this);
      const warn = typeof this.warn === "function" ? this.warn.bind(this) : undefined;
      return withGeneration((current) => {
        const { convex, local } = projectRoots();
        addWatchFile?.(convex);
        for (const dir of local) addWatchFile?.(dir);
        for (const file of current.files) addWatchFile?.(file);
        if (id === RESOLVED_VIRTUAL_MODULE_ID) {
          if (!state.reported) {
            state.reported = true;
            for (const message of current.diagnostics.map(renderDiagnostic)) {
              if (warn === undefined) console.warn(message);
              else warn(message);
            }
          }
          return current.registry;
        }
        if (id === RESOLVED_VIRTUAL_IDENTITY_MODULE_ID) return current.identity;
        const sourcePath = fromVirtualFacadeId(id.slice(1));
        if (sourcePath === undefined) return null;
        const moduleId = current.localIds.get(sourcePath);
        if (moduleId === undefined) return null;
        return renderLocalShim(
          moduleId,
          current.graphHash,
          sourcePath,
          current.localExports.get(moduleId),
        );
      });
    },

    vite: {
      configResolved(config) {
        setRoot(config.root);
      },
      configureServer(server) {
        if (options.disabled) return;
        const { convex, local } = projectRoots();
        server.watcher.add(convex);
        for (const dir of local) server.watcher.add(dir);
      },
      handleHotUpdate(ctx) {
        const { convex, local } = projectRoots();
        if (
          options.disabled ||
          (!isPluginSource(ctx.file, convex) &&
            !local.some((dir) => isPluginSource(ctx.file, dir)) &&
            state.current?.files.has(path.normalize(ctx.file)) !== true)
        ) {
          return;
        }
        state.current = undefined;
        state.reported = false;
        state.scan = undefined;
        const virtualModule = ctx.server.moduleGraph.getModuleById(RESOLVED_VIRTUAL_MODULE_ID);
        const identityModule = ctx.server.moduleGraph.getModuleById(
          RESOLVED_VIRTUAL_IDENTITY_MODULE_ID,
        );
        const invalidated = [virtualModule, identityModule].filter(
          (module) => module !== undefined,
        );
        for (const module of invalidated) ctx.server.moduleGraph.invalidateModule(module);
        return invalidated.length ? [...ctx.modules, ...invalidated] : undefined;
      },
    },

    webpack(compiler) {
      setRoot(compiler.context || state.root);
    },

    rspack(compiler) {
      setRoot(compiler.context || state.root);
    },
  };
});

/**
 * Bundler adapters that generate the embedded registry and identity modules.
 *
 * @returns The adapter for Vite, Rollup, Rolldown, Webpack, Rspack, or esbuild.
 */
export const convexEmbeddedUnplugin = unplugin as ConvexEmbeddedUnplugin;

export default convexEmbeddedUnplugin;

function renderDiagnostic(diagnostic: EmbeddedModuleDiagnostic): string {
  return `convex-embedded: ${diagnostic.moduleId} (${diagnostic.file}) exports ${diagnostic.exports.join(
    ", ",
  )} but registers no embedded function; the device manifest has no entry for it.`;
}

function isPluginSource(file: string, dir: string): boolean {
  const resolved = path.resolve(file);
  if (!isInside(resolved, dir)) return false;
  if (!TS_EXTENSIONS.test(resolved)) return false;
  if (/\.d\.(?:ts|mts|cts)$/.test(resolved)) return false;
  return path
    .relative(dir, resolved)
    .split(path.sep)
    .every((part) => part !== "_generated");
}

function isRelativeOrAbsoluteImport(id: string): boolean {
  return id.startsWith(".") || path.isAbsolute(id);
}

function resolveDirectoryProbe(
  id: string,
  roots: EmbeddedProjectRoots,
  schemaPath: string | undefined,
): string | null {
  const directory = path.resolve(id);
  if (directory !== roots.convex && !roots.local.includes(directory)) return null;
  return path.resolve(roots.convex, schemaPath ?? DEFAULT_SCHEMA_PATH);
}

function resolveLocalImport(
  id: string,
  importer: string,
  localIds: Map<string, string>,
): string | undefined {
  if (importer.startsWith("\0")) return undefined;
  const base = path.normalize(
    path.isAbsolute(id) ? id : path.resolve(path.dirname(importer.split("?")[0]!), id),
  );
  for (const sourcePath of localIds.keys()) {
    if (sourcePath === base) return sourcePath;
    const extension = path.extname(sourcePath);
    if (extension !== "" && sourcePath.slice(0, -extension.length) === base) return sourcePath;
    if (path.dirname(sourcePath) === base && path.basename(sourcePath, extension) === "index") {
      return sourcePath;
    }
  }
  return undefined;
}
