import { EmbeddedDefinitionError, EmbeddedInvariantError, errorMessage } from "../lib/error";
import { createReadStream } from "node:fs";
import { copyFile, mkdir, readdir, readFile, rm, writeFile } from "node:fs/promises";
import type { IncomingMessage, ServerResponse } from "node:http";
import path from "node:path";

import { ICU_DATA } from "../lib/icu";
import { record, text } from "../lib/record";
import { PACK_SERVED } from "../lib/served";
import type { EmbeddedSchema } from "../schema/define";
import type { Layout } from "./application";
import type { Bundle } from "./bundle";
import { Plugin } from "./plugin";
import {
  DEVICE_SERVER_ENTRY,
  MODULE_ENTRY,
  QUERIES_ENTRY,
  SERVER_ENTRY,
  Virtual,
  VIRTUAL_IDENTITY_MODULE_ID,
  VIRTUAL_MODULE_ID,
} from "./virtual";
import type {
  Compiled,
  Declared,
  Found,
  Reopened,
  Shipped,
} from "../../../../docs/spec/runtime/bundler.yaml";
import type { Embed, Served } from "../../../../docs/spec/runtime/pack/place.yaml";
import type { Signed, Trusted, Unsigned } from "../../../../docs/spec/runtime/pack/signature.yaml";

/** {@link Shipped} {@link Found} */
export interface ConvexEmbeddedMetroOptions extends Layout {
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

interface MetroHandlers {
  resolveRequest(
    context: MetroResolverContext,
    moduleName: string,
    platform: string | null,
  ): unknown;
  enhanceMiddleware(middleware: MetroMiddleware, server: unknown): MetroMiddleware;
}

// docs/spec/runtime/bundler.yaml, Declared
interface MetroConfigShape {
  projectRoot?: string;
  watchFolders?: readonly string[];
  resolver?: { resolveRequest?: MetroHandlers["resolveRequest"] | null; [key: string]: unknown };
  server?: {
    enhanceMiddleware?: MetroHandlers["enhanceMiddleware"] | null;
    [key: string]: unknown;
  };
}

/** {@link Shipped} */
class Metro {
  private readonly files: ReadonlySet<string>;
  /** {@link Shipped} {@link Served} */
  private readonly served = new Map<string, string>();
  private readonly registryPath: string;
  private readonly identityPath: string;

  constructor(
    private readonly bundle: Bundle,
    private readonly cache: string,
    private readonly previous: MetroResolveRequest | undefined,
  ) {
    this.files = new Set([bundle.project.generatedPath, bundle.project.localPath, ...bundle.files]);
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
      // docs/spec/runtime/bundler.yaml, Shipped
      ...(await readdir(shims)).flatMap((entry) => {
        const stale = path.join(shims, entry);
        return current.has(stale) ? [] : [rm(stale, { force: true })];
      }),
    ]);
    return metro;
  }

  /** {@link Shipped} {@link Embed} */
  private async ship(): Promise<void> {
    if (!bundling(process.argv)) return;
    const output = required(process.argv, "--bundle-output");
    const ios = required(process.argv, "--platform") === "ios";
    const dir = ios ? required(process.argv, "--assets-dest") : path.dirname(output);
    await mkdir(dir, { recursive: true });
    const shipped = [...this.served].filter(([name]) => name !== ICU_DATA.file);
    // docs/spec/runtime/bundler.yaml, Shipped
    const stale = (await readdir(dir)).filter(
      (name) => /\.(sec|manifest)$/.test(name) && !this.served.has(name),
    );
    await Promise.all([
      ...shipped.map(([name, file]) => copyFile(file, path.join(dir, name))),
      ...stale.map((name) => rm(path.join(dir, name), { force: true })),
    ]);
  }

  /** {@link Served} */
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

  /** {@link Reopened} */
  async refuse(error: unknown): Promise<void> {
    const message = errorMessage(error);
    await write(this.registryPath, `throw new Error(${JSON.stringify(message)});\n`);
  }

  resolve(context: MetroResolverContext, moduleName: string, platform: string | null): unknown {
    if (moduleName === VIRTUAL_MODULE_ID) return this.forward(context, this.registryPath, platform);
    if (moduleName === VIRTUAL_IDENTITY_MODULE_ID) {
      return this.forward(context, this.identityPath, platform);
    }
    if ([SERVER_ENTRY, MODULE_ENTRY, QUERIES_ENTRY].includes(moduleName))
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

  /** {@link Shipped} */
  private shim(moduleId: string): string {
    return path.join(
      this.cache,
      "local",
      `${Buffer.from(moduleId, "utf8").toString("base64url")}.js`,
    );
  }

  /** {@link Shipped} */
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

/** {@link Reopened} */
class Live {
  private reopened: Promise<void> = Promise.resolve();
  private readonly servers = new Set<unknown>();

  private constructor(
    private readonly plugin: Plugin,
    private readonly cache: string,
    private readonly previous: MetroResolveRequest | undefined,
    private metro: Metro,
  ) {}

  static async open(
    plugin: Plugin,
    cache: string,
    previous: MetroResolveRequest | undefined,
  ): Promise<Live> {
    const metro = await Metro.open(await plugin.open(), cache, previous);
    return new Live(plugin, cache, previous, metro);
  }

  serve(request: IncomingMessage, response: ServerResponse, next: () => void): void {
    this.metro.serve(request, response, next);
  }

  resolve(context: MetroResolverContext, moduleName: string, platform: string | null): unknown {
    return this.metro.resolve(context, moduleName, platform);
  }

  /** {@link Reopened} */
  watch(server: unknown): void {
    if (this.servers.has(server)) return;
    const watcher = method(method(method(server, "getBundler"), "getBundler"), "getWatcher");
    const on = record(watcher)?.on;
    if (typeof on !== "function")
      throw new EmbeddedDefinitionError(
        "Metro's development server has no watcher (`getBundler().getBundler().getWatcher().on`), so the embedded bundle could not follow its sources.",
      );
    on.call(watcher, "change", (event: unknown) => this.change(event));
    this.servers.add(server);
  }

  /** {@link Reopened} */
  private change(event: unknown): void {
    this.reopened = this.reopened
      .then(() => this.reopen(event))
      .catch((error: unknown) => {
        process.emitWarning(error instanceof Error ? error : String(error));
      });
  }

  private async reopen(event: unknown): Promise<void> {
    try {
      const files = changed(event);
      if (files === undefined)
        throw new EmbeddedDefinitionError(
          "Metro's watcher reported a change of a shape the embedded bundle cannot read (`changes` with `addedFiles`, `modifiedFiles` and `removedFiles`).",
        );
      if (files.filter((file) => this.plugin.invalidate(file)).length === 0) return;
      this.metro = await Metro.open(await this.plugin.open(), this.cache, this.previous);
    } catch (error) {
      await this.metro.refuse(error);
    }
  }
}

/** {@link Found} {@link Shipped} {@link Embed} {@link Served} */
export async function withConvexEmbedded<Config extends MetroConfigShape>(
  config: Config,
  options: ConvexEmbeddedMetroOptions = {},
): Promise<Config> {
  const { pack, ...input } = options;
  const plugin = new Plugin(input, config.projectRoot ?? process.cwd(), pack?.signingKey);
  const cache = path.join(plugin.application.root, "node_modules", ".cache", "convex-embedded");
  const live = await Live.open(plugin, cache, installedResolver(config.resolver?.resolveRequest));
  const resolveRequest: MetroResolveRequest = (context, moduleName, platform) =>
    live.resolve(context, moduleName, platform);
  const enhance = installedEnhance(config.server?.enhanceMiddleware);
  const enhanceMiddleware: MetroEnhance = (middleware, server) => {
    live.watch(server);
    const inner = enhance === undefined ? middleware : enhance(middleware, server);
    return (request, response, next) =>
      live.serve(request, response, () => inner(request, response, next));
  };
  // docs/spec/runtime/bundler.yaml, Shipped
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

/** {@link Reopened} */
function method(value: unknown, name: string): unknown {
  const found = record(value)?.[name];
  return typeof found === "function" ? found.call(value) : undefined;
}

/** {@link Reopened} */
function changed(event: unknown): string[] | undefined {
  const fields = record(event);
  const changes = record(fields?.changes);
  const root = text(fields?.rootDir);
  if (changes === undefined || root === undefined) return undefined;
  const files: string[] = [];
  for (const key of ["addedFiles", "modifiedFiles", "removedFiles"]) {
    const entries = items(changes[key]);
    if (entries === undefined) return undefined;
    for (const entry of entries) {
      const file = Array.isArray(entry) ? text(entry[0]) : undefined;
      if (file === undefined) return undefined;
      files.push(path.resolve(root, file));
    }
  }
  return files;
}

/** {@link Reopened} */
function items(value: unknown): Iterable<unknown> | undefined {
  if (typeof value !== "object" || value === null || !(Symbol.iterator in value)) return undefined;
  const iterate = value[Symbol.iterator];
  return typeof iterate === "function"
    ? { [Symbol.iterator]: () => iterate.call(value) }
    : undefined;
}

/** {@link Embed} */
function bundling(argv: readonly string[]): boolean {
  return argv.some((arg) => arg === "bundle" || arg === "export:embed");
}

/** {@link Embed} */
function flag(argv: readonly string[], name: string): string | undefined {
  for (const [at, arg] of argv.entries()) {
    if (arg === name) return argv[at + 1];
    if (arg.startsWith(`${name}=`)) return arg.slice(name.length + 1);
  }
  return undefined;
}

/** {@link Embed} */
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

/** {@link Declared} */
function installedEnhance(
  value: MetroHandlers["enhanceMiddleware"] | null | undefined,
): MetroEnhance | undefined {
  return typeof value === "function" ? value : undefined;
}

/** {@link Declared} */
function installedResolver(
  value: MetroHandlers["resolveRequest"] | null | undefined,
): MetroResolveRequest | undefined {
  return typeof value === "function" ? value : undefined;
}

async function write(file: string, contents: string): Promise<void> {
  try {
    if ((await readFile(file, "utf8")) === contents) return;
  } catch {}
  await writeFile(file, contents);
}
