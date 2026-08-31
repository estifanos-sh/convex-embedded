/**
 * Metro adapter for embedded Convex application modules.
 *
 * @remarks
 * Metro does not expose virtual modules, so this adapter materializes the
 * generated registry in its project cache and resolves the virtual imports to
 * those files. The returned promise can be exported directly from
 * `metro.config.js`.
 *
 * @example
 * ```ts
 * import { getDefaultConfig } from "expo/metro-config";
 * import { withConvexEmbedded } from "@estifanos-sh/convex-embedded/metro";
 * import schema from "./convex/schema";
 *
 * export default withConvexEmbedded(getDefaultConfig(__dirname), { schema });
 * ```
 *
 * @packageDocumentation
 */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";

import { generateEmbedded, type EmbeddedBundleInput } from "./bundle";
import {
  fromVirtualSourceId,
  renderEmbeddedBundle,
  renderEmbeddedIdentity,
  renderLocalShim,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
  VIRTUAL_SOURCE_MODULE_PREFIX,
} from "./virtual";
import { analyzeEmbeddedSchema, type ConvexEmbeddedSchema } from "../schema/define";

/** Options for {@link withConvexEmbedded}. @public */
export interface ConvexEmbeddedMetroOptions extends Omit<EmbeddedBundleInput, "analysis" | "root"> {
  /** Disable generation and return the original Metro configuration unchanged. */
  disabled?: boolean;
  /** Project root. Defaults to Metro's `projectRoot`, then `process.cwd()`. */
  root?: string;
  /** Live schema the registry inlines and the generated contract is written from. */
  schema: ConvexEmbeddedSchema;
}

interface MetroResolverContext {
  originModulePath?: string;
  resolveRequest(
    context: MetroResolverContext,
    moduleName: string,
    platform: string | null,
  ): unknown;
}

type MetroResolveRequest = (
  context: MetroResolverContext,
  moduleName: string,
  platform: string | null,
) => unknown;

interface MetroConfigShape {
  projectRoot?: string;
  resolver?: {
    resolveRequest?: MetroResolveRequest;
    [key: string]: unknown;
  };
}

interface MetroResolution {
  filePath?: string;
}

/**
 * Adds embedded Convex module generation and resolution to a Metro config.
 *
 * @remarks
 * Existing resolver customizations are preserved and receive every unrelated
 * request. Encoded source requests are limited to the files discovered in the
 * Convex module graph. Restart Metro after changing the schema or any device
 * function source so its registry and identity are regenerated.
 *
 * @public
 */
export async function withConvexEmbedded<Config extends object>(
  config: Config,
  options: ConvexEmbeddedMetroOptions,
): Promise<Config> {
  if (options.disabled) return config;

  const current = config as Config & MetroConfigShape;
  const root = path.resolve(options.root ?? current.projectRoot ?? process.cwd());
  const { bundle } = await generateEmbedded({
    analysis: analyzeEmbeddedSchema(options.schema),
    convexDir: options.convexDir,
    generatedPath: options.generatedPath,
    local: options.local,
    root,
    schemaPath: options.schemaPath,
  });
  const cacheDir = path.join(root, "node_modules", ".cache", "convex-embedded");
  const registryPath = path.join(cacheDir, "registry.js");
  const identityPath = path.join(cacheDir, "identity.js");
  const localShimPaths = new Map(
    Object.entries(bundle.localModules).map(([moduleId, module]) => [
      path.normalize(module.file),
      path.join(cacheDir, "local", `${Buffer.from(moduleId, "utf8").toString("base64url")}.js`),
    ]),
  );
  await mkdir(path.join(cacheDir, "local"), { recursive: true });
  await Promise.all([
    writeIfChanged(registryPath, renderEmbeddedBundle(bundle)),
    writeIfChanged(identityPath, renderEmbeddedIdentity(bundle)),
    ...Object.entries(bundle.localModules).map(async ([moduleId, module]) => {
      const shim = localShimPaths.get(path.normalize(module.file));
      if (shim === undefined) throw new Error(`Missing local shim path for ${moduleId}.`);
      await writeIfChanged(
        shim,
        renderLocalShim(
          moduleId,
          bundle.moduleGraphHash,
          module.file,
          bundle.localExports[moduleId],
        ),
      );
    }),
  ]);
  for (const diagnostic of bundle.diagnostics) {
    console.warn(
      `convex-embedded: ${diagnostic.moduleId} (${diagnostic.file}) exports ${diagnostic.exports.join(
        ", ",
      )} but registers no embedded function; the device manifest has no entry for it.`,
    );
  }

  const sourceFiles = new Set(
    [
      bundle.schemaPath,
      bundle.generatedPath,
      ...bundle.sourceFiles,
      ...Object.values(bundle.modules),
      ...Object.values(bundle.localModules).map((module) => module.file),
    ].map((file) => path.normalize(file)),
  );
  const generated = new Map([
    [VIRTUAL_MODULE_ID, registryPath],
    [VIRTUAL_IDENTITY_MODULE_ID, identityPath],
  ]);
  const previous = current.resolver?.resolveRequest;
  const resolveMapped = (
    context: MetroResolverContext,
    moduleName: string,
    platform: string | null,
  ): unknown =>
    previous
      ? previous(context, moduleName, platform)
      : context.resolveRequest(context, moduleName, platform);
  const resolveRequest: MetroResolveRequest = (context, moduleName, platform) => {
    const generatedPath = generated.get(moduleName);
    if (generatedPath !== undefined) {
      return resolveMapped(context, generatedPath, platform);
    }
    if (moduleName.startsWith(VIRTUAL_SOURCE_MODULE_PREFIX)) {
      const sourcePath = fromVirtualSourceId(moduleName);
      if (sourcePath === undefined || !sourceFiles.has(path.normalize(sourcePath))) {
        throw new Error(`Rejected an embedded Convex source outside the generated module graph.`);
      }
      return resolveMapped(context, sourcePath, platform);
    }
    const importedSourcePath = resolveSourceImport(context, moduleName, sourceFiles);
    if (importedSourcePath !== undefined) {
      return resolveMapped(context, importedSourcePath, platform);
    }
    const resolved = previous
      ? previous(context, moduleName, platform)
      : context.resolveRequest(context, moduleName, platform);
    const sourcePath = resolvedMetroSourcePath(resolved);
    const shim = sourcePath === undefined ? undefined : localShimPaths.get(sourcePath);
    return shim === undefined ? resolved : resolveMapped(context, shim, platform);
  };

  return {
    ...current,
    resolver: {
      ...current.resolver,
      resolveRequest,
    },
  } as Config;
}

/**
 * Metro resolves the literal filename in a relative import. TypeScript's ESM
 * convention deliberately writes `.js` in source imports that compile to
 * JavaScript, while this adapter serves the original TypeScript graph. Map
 * only those requests whose TypeScript target was already admitted to the
 * embedded graph; unrelated imports stay entirely under Metro's resolver.
 */
function resolveSourceImport(
  context: MetroResolverContext,
  moduleName: string,
  sourceFiles: ReadonlySet<string>,
): string | undefined {
  if (!moduleName.startsWith(".") || !moduleName.endsWith(".js")) return undefined;
  if (context.originModulePath === undefined) return undefined;
  const stem = path.resolve(path.dirname(context.originModulePath), moduleName.slice(0, -3));
  for (const extension of [".ts", ".tsx", ".mts", ".cts"] as const) {
    const candidate = path.normalize(`${stem}${extension}`);
    if (sourceFiles.has(candidate)) return candidate;
  }
  return undefined;
}

function resolvedMetroSourcePath(resolution: unknown): string | undefined {
  if (typeof resolution !== "object" || resolution === null) return undefined;
  const filePath = (resolution as MetroResolution).filePath;
  return typeof filePath === "string" ? path.normalize(filePath) : undefined;
}

async function writeIfChanged(file: string, contents: string): Promise<void> {
  try {
    if ((await readFile(file, "utf8")) === contents) return;
  } catch {}
  await writeFile(file, contents);
}
