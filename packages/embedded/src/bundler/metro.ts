import { record } from "../lib/record";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";

import { generateEmbedded, type EmbeddedBundleInput } from "./bundle";
import {
  virtualSourcePath,
  renderEmbeddedBundle,
  renderEmbeddedIdentity,
  renderLocalShim,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
  VIRTUAL_SOURCE_MODULE_PREFIX,
} from "./virtual";
import { analyzeEmbeddedSchema, type ConvexEmbeddedSchema } from "../schema/define";

/**
 * Metro integration settings for an embedded Convex application.
 *
 * @remarks
 * The integration writes generated registry and identity modules under the
 * project's Metro cache and resolves only sources admitted to that graph.
 */
export interface ConvexEmbeddedMetroOptions extends Omit<EmbeddedBundleInput, "analysis" | "root"> {
  /** Leaves the Metro resolver unchanged. */
  disabled?: boolean;
  /** Application root used for source and cache resolution. */
  root?: string;
  /** Placement-aware Convex schema used to generate the device graph. */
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

// What this adapter reads from a Metro config. Metro's own types are not a dependency, so the
// resolver it may already carry is only known to be a function here.
interface MetroConfigShape {
  projectRoot?: string;
  resolver?: { resolveRequest?: unknown; [key: string]: unknown };
}

/**
 * Adds embedded registry resolution to a Metro configuration.
 *
 * @typeParam Config Concrete Metro configuration shape.
 * @param config Existing Metro configuration.
 * @param options Embedded schema and source-location settings.
 * @returns The configuration with its resolver extended for generated embedded modules.
 * @throws {Error} When a generated local source falls outside the admitted graph.
 */
export async function withConvexEmbedded<Config extends MetroConfigShape>(
  config: Config,
  options: ConvexEmbeddedMetroOptions,
): Promise<Config> {
  if (options.disabled) return config;

  const root = path.resolve(options.root ?? config.projectRoot ?? process.cwd());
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
  const previous = installedResolver(config.resolver?.resolveRequest);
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
      const sourcePath = virtualSourcePath(moduleName);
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
    ...config,
    resolver: {
      ...config.resolver,
      resolveRequest,
    },
  };
}

/** A resolver Metro already carries, typed by the contract every Metro resolver honors. */
function installedResolver(value: unknown): MetroResolveRequest | undefined {
  return typeof value === "function" ? (value as MetroResolveRequest) : undefined;
}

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
  const filePath = record(resolution)?.filePath;
  return typeof filePath === "string" ? path.normalize(filePath) : undefined;
}

async function writeIfChanged(file: string, contents: string): Promise<void> {
  try {
    if ((await readFile(file, "utf8")) === contents) return;
  } catch {}
  await writeFile(file, contents);
}
