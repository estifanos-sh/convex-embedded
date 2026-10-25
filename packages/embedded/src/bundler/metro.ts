import { EmbeddedDefinitionError, EmbeddedInvariantError } from "../lib/error";
import { createReadStream } from "node:fs";
import { copyFile, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import type { IncomingMessage, ServerResponse } from "node:http";
import path from "node:path";

import { ICU_DATA } from "../lib/icu";
import { record } from "../lib/record";
import { PACK_SERVED } from "../lib/served";
import type { EmbeddedSchema } from "../schema/define";
import { Bundle } from "./bundle";
import type { Layout } from "./plugin";
import { Project } from "./project";
import {
  DEVICE_SERVER_ENTRY,
  MODULE_ENTRY,
  SERVER_ENTRY,
  Virtual,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
} from "./virtual";

/**
 * Metro integration settings for an embedded Convex application.
 *
 * @remarks
 * The integration writes generated registry and identity modules under the
 * project's Metro cache and resolves only sources admitted to that graph.
 */
export interface ConvexEmbeddedMetroOptions extends Layout {
  /** Application root used for source and cache resolution. */
  root?: string;
  /** Placement-aware Convex schema used to generate the device graph. */
  schema: EmbeddedSchema;
  /** How the device pack is built. */
  pack?: {
    /**
     * The developer's Ed25519 private key as PKCS #8 PEM, read from an environment variable in
     * CI. The pack's manifest is signed with it and carries its public half, the key a device
     * checks every pack it downloads against; a pack built without one is installed only as the
     * app bundles it.
     */
    signingKey?: string;
  };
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

type MetroMiddleware = (
  request: IncomingMessage,
  response: ServerResponse,
  next: () => void,
) => void;

type MetroEnhance = (middleware: MetroMiddleware, server: unknown) => MetroMiddleware;

// What this adapter reads from a Metro config. Metro's own types are not a dependency, so the
// resolver it may already carry is only known to be a function here.
interface MetroConfigShape {
  projectRoot?: string;
  watchFolders?: readonly string[];
  resolver?: { resolveRequest?: unknown; [key: string]: unknown };
  server?: { enhanceMiddleware?: unknown; [key: string]: unknown };
}

/**
 * Metro's view of one bundle: the generated modules materialized under its cache, and a
 * resolver that admits only the sources of the bundle's graph ahead of the one it replaces.
 */
class Metro {
  private readonly files: ReadonlySet<string>;
  /** The device pack's files by the name each is served and shipped under, ICU's section among them. */
  private readonly served = new Map<string, string>();
  private readonly registryPath: string;
  private readonly identityPath: string;

  constructor(
    private readonly bundle: Bundle,
    private readonly cache: string,
    private readonly previous: MetroResolveRequest | undefined,
  ) {
    this.files = new Set([bundle.project.generatedPath, ...bundle.files]);
    this.registryPath = path.join(cache, "registry.js");
    this.identityPath = path.join(cache, "identity.js");
    const { pack } = bundle;
    if (pack === undefined) return;
    for (const [name, { file }] of Object.entries(pack.files)) this.served.set(name, file);
    this.served.set(pack.icu.name, pack.icu.file);
  }

  static async open(
    bundle: Bundle,
    cache: string,
    previous: MetroResolveRequest | undefined,
  ): Promise<Metro> {
    const metro = new Metro(bundle, cache, previous);
    const shims = path.join(cache, "local");
    await mkdir(shims, { recursive: true });
    const current = new Set(
      Object.keys(bundle.localModules).map((moduleId) => metro.shim(moduleId)),
    );
    await Promise.all([
      write(metro.registryPath, bundle.virtual.registry("name")),
      metro.ship(),
      write(metro.identityPath, bundle.virtual.identity()),
      ...Object.entries(bundle.localModules).map(async ([moduleId, module]) => {
        const facade = bundle.virtual.facade(module.file);
        if (facade === undefined)
          throw new EmbeddedInvariantError(`Missing local facade for ${moduleId}.`);
        await write(metro.shim(moduleId), facade);
      }),
      // A facade left behind by a device-only module the project no longer has would still
      // import a source outside the graph.
      ...(await readdir(shims)).flatMap((entry) => {
        const stale = path.join(shims, entry);
        return current.has(stale) ? [] : [rm(stale, { force: true })];
      }),
    ]);
    return metro;
  }

  /**
   * Puts the device pack's files where a release build's app carries its resources and the library
   * places them from: an iOS bundle's root, which Expo's and React Native's bundling commands name
   * `--assets-dest` (their `--bundle-output` is a file Hermes compiles into the bundle from
   * outside it), and an Android package's assets, the directory of the bundle `--bundle-output`
   * names. Metro tells a configuration nothing of either, so the paths are the command's own.
   * ICU's section is the package's own, which the app carries already.
   */
  private async ship(): Promise<void> {
    if (!bundling(process.argv)) return;
    const output = required(process.argv, "--bundle-output");
    const ios = required(process.argv, "--platform") === "ios";
    const dir = ios ? required(process.argv, "--assets-dest") : path.dirname(output);
    await mkdir(dir, { recursive: true });
    const shipped = [...this.served].filter(([name]) => name !== ICU_DATA.file);
    // A build's output directory outlives the build, so a file an earlier pack named goes.
    const stale = (await readdir(dir)).filter(
      (name) => /\.(sec|manifest)$/.test(name) && !this.served.has(name),
    );
    await Promise.all([
      ...shipped.map(([name, file]) => copyFile(file, path.join(dir, name))),
      ...stale.map((name) => rm(path.join(dir, name), { force: true })),
    ]);
  }

  /** Serves the device pack's files under `PACK_SERVED` to an app whose bundle this server serves. */
  serve(request: IncomingMessage, response: ServerResponse, next: () => void): void {
    const url = request.url ?? "";
    if (!url.startsWith(PACK_SERVED)) return next();
    const file = this.served.get(url.slice(PACK_SERVED.length));
    if (file === undefined) {
      response.statusCode = 404;
      response.end();
      return;
    }
    response.setHeader("Content-Type", "application/octet-stream");
    createReadStream(file)
      .on("error", () => response.destroy())
      .pipe(response);
  }

  resolve(context: MetroResolverContext, moduleName: string, platform: string | null): unknown {
    if (moduleName === VIRTUAL_MODULE_ID) return this.forward(context, this.registryPath, platform);
    if (moduleName === VIRTUAL_IDENTITY_MODULE_ID) {
      return this.forward(context, this.identityPath, platform);
    }
    if (moduleName === SERVER_ENTRY || moduleName === MODULE_ENTRY)
      return this.forward(context, DEVICE_SERVER_ENTRY, platform);
    if (moduleName.startsWith(Virtual.source.prefix)) {
      const source = Virtual.source.decode(moduleName);
      if (source === undefined || !this.files.has(source)) {
        throw new EmbeddedDefinitionError(
          `Rejected an embedded Convex source outside the generated module graph.`,
        );
      }
      return this.forward(context, source, platform);
    }
    const imported = this.sourceImport(context, moduleName);
    if (imported !== undefined) return this.forward(context, imported, platform);
    const resolved = this.forward(context, moduleName, platform);
    const filePath = record(resolved)?.filePath;
    const moduleId = typeof filePath === "string" ? this.bundle.local(filePath) : undefined;
    return moduleId === undefined ? resolved : this.forward(context, this.shim(moduleId), platform);
  }

  private forward(
    context: MetroResolverContext,
    moduleName: string,
    platform: string | null,
  ): unknown {
    return this.previous
      ? this.previous(context, moduleName, platform)
      : context.resolveRequest(context, moduleName, platform);
  }

  /** Where the facade of the device-only module `moduleId` is materialized. */
  private shim(moduleId: string): string {
    return path.join(
      this.cache,
      "local",
      `${Buffer.from(moduleId, "utf8").toString("base64url")}.js`,
    );
  }

  /** A `.js` relative import spelled for a TypeScript source in the graph. */
  private sourceImport(context: MetroResolverContext, moduleName: string): string | undefined {
    if (!moduleName.startsWith(".") || !moduleName.endsWith(".js")) return undefined;
    if (context.originModulePath === undefined) return undefined;
    const stem = path.resolve(path.dirname(context.originModulePath), moduleName.slice(0, -3));
    for (const extension of [".ts", ".tsx", ".mts", ".cts"]) {
      const candidate = path.normalize(`${stem}${extension}`);
      if (this.files.has(candidate)) return candidate;
    }
    return undefined;
  }
}

/**
 * Adds embedded registry resolution to a Metro configuration: writes the generated files every
 * adapter writes (`convex/embedded.generated.ts`, `convex/embeddedTransport/`, and
 * `convex/embeddedSearch.ts` when needed), compiles the device pack, and serves it from the
 * development server. `react-native bundle` and `expo export:embed` must name where the app
 * carries its resources (`--assets-dest` on iOS). Restart Metro after changing the schema or the
 * device function graph. See `/platform/native`.
 *
 * @typeParam Config Concrete Metro configuration shape.
 * @param config Existing Metro configuration.
 * @param options Embedded schema and source-location settings.
 * @returns The configuration with its resolver extended for generated embedded modules.
 * @throws {@link EmbeddedError} `EMBEDDED_DEFINITION` when the application cannot be built for
 * the device, or a bundling command names no place for the pack.
 * @example
 * ```ts
 * export default withConvexEmbedded(getDefaultConfig(import.meta.dirname), {
 *   local: "local",
 *   schema,
 * });
 * ```
 */
export async function withConvexEmbedded<Config extends MetroConfigShape>(
  config: Config,
  options: ConvexEmbeddedMetroOptions,
): Promise<Config> {
  const root = path.resolve(options.root ?? config.projectRoot ?? process.cwd());
  const bundle = await Bundle.open(
    new Project({ ...options, analysis: options.schema.analysis, root }),
  );
  await bundle.generated.write();
  await bundle.compile(options.pack?.signingKey);
  await bundle.generated.write();
  const cache = path.join(root, "node_modules", ".cache", "convex-embedded");
  const metro = await Metro.open(bundle, cache, installedResolver(config.resolver?.resolveRequest));
  const resolveRequest: MetroResolveRequest = (context, moduleName, platform) =>
    metro.resolve(context, moduleName, platform);
  const enhance = installedEnhance(config.server?.enhanceMiddleware);
  const enhanceMiddleware: MetroEnhance = (middleware, server) => {
    const inner = enhance === undefined ? middleware : enhance(middleware, server);
    return (request, response, next) =>
      metro.serve(request, response, () => inner(request, response, next));
  };
  // Metro resolves only files under its project root and watch folders.
  const watched = [config.projectRoot ?? process.cwd(), ...(config.watchFolders ?? [])].some(
    (folder) => within(path.resolve(folder), cache),
  );
  return {
    ...config,
    ...(watched ? {} : { watchFolders: [...(config.watchFolders ?? []), cache] }),
    resolver: { ...config.resolver, resolveRequest },
    server: { ...config.server, enhanceMiddleware },
  };
}

/**
 * Whether `argv` is a command that embeds the bundle in an application, not a development server
 * or a plain `expo export` (web builds, and updates, which carry no pack yet).
 */
function bundling(argv: readonly string[]): boolean {
  return argv.some((arg) => arg === "bundle" || arg === "export:embed");
}

/** The value the command line `argv` gives the option `name`, as `--name value` or `--name=value`. */
function flag(argv: readonly string[], name: string): string | undefined {
  for (const [at, arg] of argv.entries()) {
    if (arg === name) return argv[at + 1];
    if (arg.startsWith(`${name}=`)) return arg.slice(name.length + 1);
  }
  return undefined;
}

/** `flag`, refused when a bundling command omits it: the app would open without its functions. */
function required(argv: readonly string[], name: string): string {
  const value = flag(argv, name);
  if (value === undefined || value === "")
    throw new EmbeddedDefinitionError(
      `The bundling command names no ${name}, so the device pack has nowhere to ship: pass it to \`react-native bundle\` or \`expo export:embed\`.`,
    );
  return value;
}

function within(folder: string, file: string): boolean {
  return file.startsWith(`${folder}${path.sep}`);
}

/** A middleware enhancer Metro already carries, typed by the contract Metro calls it with. */
function installedEnhance(value: unknown): MetroEnhance | undefined {
  return typeof value === "function" ? (value as MetroEnhance) : undefined;
}

/** A resolver Metro already carries, typed by the contract every Metro resolver honors. */
function installedResolver(value: unknown): MetroResolveRequest | undefined {
  return typeof value === "function" ? (value as MetroResolveRequest) : undefined;
}

async function write(file: string, contents: string): Promise<void> {
  try {
    if ((await readFile(file, "utf8")) === contents) return;
  } catch {}
  await writeFile(file, contents);
}
