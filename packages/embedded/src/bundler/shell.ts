import { compare } from "../lib/compare";
import { readFile, readdir, writeFile } from "node:fs/promises";
import path from "node:path";
import type { UnpluginOptions } from "unplugin";

import { Shell } from "../browser/shell";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import type {
  Dev,
  Emitted,
  Esbuild,
  Served,
  Update,
} from "../../../../docs/spec/runtime/shell.yaml";
import type { Precached } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Emitted} */
export interface ShellFile {
  readonly path: string;
  readonly bytes: string | Uint8Array;
}

// docs/spec/runtime/bundler.yaml, Declared
type WebpackCompiler = Parameters<NonNullable<UnpluginOptions["webpack"]>>[0];
type RspackCompiler = Parameters<NonNullable<UnpluginOptions["rspack"]>>[0];
type PluginBuild = Parameters<NonNullable<NonNullable<UnpluginOptions["esbuild"]>["setup"]>>[0];
type BuildResult = Parameters<Parameters<PluginBuild["onEnd"]>[0]>[0];
type BuildApp = NonNullable<NonNullable<UnpluginOptions["vite"]>["buildApp"]>;
export type ViteBuilder = Parameters<Extract<BuildApp, { handler: unknown }>["handler"]>[0];
export type ViteEnvironmentConfig = ViteBuilder["environments"][string]["config"];

/** {@link Precached} */
type Vite = "bundle" | "written" | "app";

type State = { kind: "on"; base: string; vite: Vite } | { kind: "off" };

const CACHE_PREFIX = "convex-embedded-shell-";

/** {@link Emitted} {@link Dev} */
export class ShellWorker {
  private state: State = { kind: "on", base: "", vite: "bundle" };

  /** {@link Emitted} */
  configure(base: string): void {
    this.state = { kind: "on", base: ShellWorker.base(base), vite: "bundle" };
  }

  /** {@link Dev} */
  off(): void {
    this.state = { kind: "off" };
  }

  get on(): boolean {
    return this.state.kind === "on";
  }

  /** {@link Dev} */
  get url(): string | null {
    return this.state.kind === "on" ? `${this.state.base}${Shell.FILE}` : null;
  }

  /** {@link Update} */
  render(files: readonly ShellFile[]): string {
    const kept = files
      .map((file) => ({ bytes: file.bytes, path: file.path.split("\\").join("/") }))
      .filter((file) => ShellWorker.cached(file.path))
      .sort((left, right) => compare(left.path, right.path));
    const version = new Hasher(Domain.SHELL);
    for (const file of kept)
      version
        .text(file.path)
        .bytes(typeof file.bytes === "string" ? new TextEncoder().encode(file.bytes) : file.bytes);
    return worker(
      Hex.encode(version.finish()),
      kept.map((file) => file.path),
    );
  }

  /** {@link Precached} */
  start(): void {
    if (this.state.kind === "on") this.state = { ...this.state, vite: "app" };
  }

  /** {@link Precached} */
  wrote(): void {
    if (this.state.kind === "on" && this.state.vite === "bundle")
      this.state = { ...this.state, vite: "written" };
  }

  /** {@link Precached} */
  async close(config: ViteEnvironmentConfig): Promise<void> {
    if (this.state.kind === "on" && this.state.vite === "written") await this.environment(config);
  }

  /** {@link Precached} */
  async vite(builder: ViteBuilder): Promise<void> {
    if (!this.on) return;
    const environments = Object.values(builder.environments);
    // docs/spec/runtime/bundler.yaml, Precached
    if (environments.every((environment) => !environment.isBuilt))
      for (const environment of environments) await builder.build(environment);
    for (const { config } of environments) await this.environment(config);
  }

  /** {@link Emitted} */
  private async write(dir: string): Promise<void> {
    const paths = (await readdir(dir, { recursive: true, withFileTypes: true }))
      .filter((entry) => entry.isFile())
      .map((entry) =>
        path.relative(dir, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"),
      )
      .filter((file) => ShellWorker.cached(file));
    const written = new Set(paths);
    const files = await Promise.all(
      paths
        .filter((file) => !/\.(?:br|gz)$/.test(file) || !written.has(file.slice(0, -3)))
        .map(async (file) => ({ bytes: await readFile(path.join(dir, file)), path: file })),
    );
    await writeFile(path.join(dir, Shell.FILE), this.render(files));
  }

  /** {@link Precached} */
  webpack(compiler: WebpackCompiler): void {
    const { publicPath } = compiler.options.output;
    this.configure(typeof publicPath === "string" ? publicPath : "");
    compiler.hooks.watchRun.tap(Shell.FILE, () => this.off());
    compiler.hooks.thisCompilation.tap(Shell.FILE, (compilation) => {
      const stage = compiler.webpack.Compilation.PROCESS_ASSETS_STAGE_REPORT;
      compilation.hooks.processAssets.tap({ name: Shell.FILE, stage }, () => {
        if (!this.on) return;
        const files = compilation
          .getAssets()
          .map((asset) => ({ bytes: asset.source.buffer(), path: asset.name }));
        const source = new compiler.webpack.sources.RawSource(this.render(files));
        compilation.emitAsset(Shell.FILE, source);
      });
    });
  }

  /** {@link Precached} */
  rspack(compiler: RspackCompiler): void {
    const { publicPath } = compiler.options.output;
    this.configure(typeof publicPath === "string" ? publicPath : "");
    compiler.hooks.watchRun.tap(Shell.FILE, () => this.off());
    compiler.hooks.thisCompilation.tap(Shell.FILE, (compilation) => {
      const stage = compiler.rspack.Compilation.PROCESS_ASSETS_STAGE_REPORT;
      compilation.hooks.processAssets.tap({ name: Shell.FILE, stage }, () => {
        if (!this.on) return;
        const files = compilation
          .getAssets()
          .map((asset) => ({ bytes: asset.source.buffer(), path: asset.name }));
        const source = new compiler.rspack.sources.RawSource(this.render(files));
        compilation.emitAsset(Shell.FILE, source);
      });
    });
  }

  /** {@link Precached} {@link Esbuild} */
  async esbuild(build: PluginBuild, result: BuildResult): Promise<void> {
    const { metafile, outputFiles } = result;
    if (!this.on || result.errors.length > 0 || metafile === undefined) return;
    const options = build.initialOptions;
    const cwd = options.absWorkingDir ?? process.cwd();
    const outdir = path.resolve(cwd, options.outdir ?? path.dirname(options.outfile ?? "out.js"));
    const written = new Map(outputFiles?.map((file) => [file.path, file.contents]));
    const outputs = Object.keys(metafile.outputs).map((output) => path.resolve(cwd, output));
    const pages = (await readdir(outdir).catch(() => []))
      .filter((name) => name.endsWith(".html"))
      .map((name) => path.join(outdir, name));
    const files = await Promise.all(
      [...new Set([...outputs, ...pages])].map(async (file) => ({
        bytes: written.get(file) ?? (await readFile(file)),
        path: path.relative(outdir, file),
      })),
    );
    const target = path.join(outdir, Shell.FILE);
    const source = this.render(files);
    if (outputFiles === undefined) {
      await writeFile(target, source);
      return;
    }
    outputFiles.push({
      contents: new TextEncoder().encode(source),
      hash: "",
      path: target,
      text: source,
    });
  }

  private async environment(config: ViteEnvironmentConfig): Promise<void> {
    if (config.consumer === "client")
      await this.write(path.resolve(config.root, config.build.outDir));
  }

  private static cached(file: string): boolean {
    return (
      file !== Shell.FILE &&
      !file.endsWith(".map") &&
      !file.split("/").some((segment) => segment.startsWith("."))
    );
  }

  private static base(base: string): string {
    if (base === "" || base === "auto" || base.startsWith(".")) return "";
    return base.endsWith("/") ? base : `${base}/`;
  }
}

/** {@link Served} {@link Update} */
function worker(version: string, files: readonly string[]): string {
  return `const CACHE = ${JSON.stringify(`${CACHE_PREFIX}${version}`)};
const FILES = ${JSON.stringify(files)};
const scope = self.registration.scope;
const shell = new Set(FILES.map((file) => new URL(file, scope).href));
const pages = [...shell].filter((href) => href.endsWith(".html"));
const index = new URL("index.html", scope).href;
const entry = pages.includes(index) ? index : pages[0];

const page = (url) => {
  const href = url.origin + url.pathname;
  const candidate = href.endsWith("/") ? href + "index.html" : href;
  return pages.includes(candidate) ? candidate : entry;
};

const cached = async (href, request) =>
  (await (await caches.open(CACHE)).match(href)) ?? fetch(request);

const precache = async () => {
  const cache = await caches.open(CACHE);
  try {
    await Promise.all(
      [...shell].map(async (href) => {
        const response = await fetch(href, { cache: "no-cache" });
        if (!response.ok) throw new TypeError(href + " answered " + response.status);
        await cache.put(href, response.redirected ? new Response(response.body, response) : response);
      }),
    );
  } catch (error) {
    await caches.delete(CACHE);
    throw error;
  }
};

self.addEventListener("install", (event) => {
  event.waitUntil(precache().then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys()) {
        if (name.startsWith(${JSON.stringify(CACHE_PREFIX)}) && name !== CACHE) await caches.delete(name);
      }
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (request.mode === "navigate") {
    const fallback = page(url);
    if (fallback !== undefined) event.respondWith(fetch(request).catch(() => cached(fallback, request)));
    return;
  }
  url.hash = "";
  if (shell.has(url.href)) event.respondWith(cached(url.href, request));
});
`;
}
