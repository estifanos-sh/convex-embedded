import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

import type { Plugin } from "esbuild";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Bundle } from "./bundle";
import { DEVICE_ENTRY, Device } from "./device";
import { DEVICE_SERVER_ENTRY } from "./virtual";

const run = promisify(execFile);

/** The package's own file at `parts` under `dist`, beside this module installed or from source. */
function packaged(...parts: string[]): string | undefined {
  const here = path.dirname(fileURLToPath(import.meta.url));
  return [path.join(here, ...parts), path.join(here, "../../dist", ...parts)].find((candidate) =>
    existsSync(candidate),
  );
}

/** The directory name a packaged native artifact of this process's platform sits under. */
function target(): string {
  const { arch, platform } = process;
  if (platform !== "linux") return `${platform}-${arch}`;
  const header = process.report.getReport() as { header?: { glibcVersionRuntime?: string } };
  return `linux-${arch}-${header.header?.glibcVersionRuntime ? "gnu" : "musl"}`;
}

/** The shim's root module, which the engine evaluates before any application module. */
function root(): string {
  const found = packaged("device/root.mjs");
  if (found === undefined)
    throw new EmbeddedDefinitionError(
      "The device shim (dist/device/root.mjs) is not part of this installation of the package.",
    );
  return found;
}

/** The embedded component's `rev` module the device runs in its own engine. */
function component(): string {
  const found = packaged("device/rev.mjs");
  if (found === undefined)
    throw new EmbeddedDefinitionError(
      "The embedded component's device module (dist/device/rev.mjs) is not part of this installation of the package.",
    );
  return found;
}

/**
 * The device pack of one bundle: the application's device functions and the shim bundled as
 * Convex's runtime bundles them (`Device`), then compiled to QuickJS bytecode by the pack compiler
 * (`crates/script`, `pack`). The compiler ships with the package beside its Node addon
 * (`dist/native/<target>/pack`); `CONVEX_EMBEDDED_PACKER`, an absolute path, names another build of
 * it. The core runs every handler from the pack (`docs/laws/engine.md`).
 */
export class Packer {
  /** The pack compiler the package carries for this platform, or the one the operator named. */
  static binary(): string {
    const named = process.env.CONVEX_EMBEDDED_PACKER;
    if (named !== undefined && named !== "") return named;
    const name = process.platform === "win32" ? "pack.exe" : "pack";
    const found = packaged("native", target(), name);
    if (found !== undefined) return found;
    throw new EmbeddedDefinitionError(
      `No pack compiler this package carries runs on ${target()}: set CONVEX_EMBEDDED_PACKER to an absolute path to one, or run \`node scripts/build.ts packer\` in a checkout to build it.`,
    );
  }

  /** The pack `bundle` compiles to. */
  static async pack(bundle: Bundle): Promise<Uint8Array> {
    const files: Record<string, string> = { ...bundle.modules };
    for (const [moduleId, module] of Object.entries(bundle.localModules))
      files[moduleId] = module.file;
    const dir = common(Object.values(files));
    files[REV_ID] = path.join(dir, REV_FILE);
    const out = await mkdtemp(path.join(tmpdir(), "convex-embedded-pack-"));
    try {
      const js = path.join(out, "js");
      await new Device(root(), dir, files, [server(), rev(path.join(dir, REV_FILE))]).write(js);
      const packed = path.join(out, "device.pack");
      await run(Packer.binary(), [packed, DEVICE_ENTRY, js]);
      return new Uint8Array(await readFile(packed));
    } finally {
      await rm(out, { force: true, recursive: true });
    }
  }
}

const REV_ID = "_component/embedded/rev";
/** Where the component's module sits under the functions directory, so no install path names it. */
const REV_FILE = "_component/embedded/rev.js";

/** Serves the component's `rev` module at `file`, a path the application's tree does not hold. */
function rev(file: string): Plugin {
  return {
    name: "convex-embedded-device-rev",
    setup(build) {
      build.onResolve({ filter: /.*/ }, (args) =>
        args.path === file ? { path: file, namespace: "convex-embedded-rev" } : undefined,
      );
      build.onLoad({ filter: /.*/, namespace: "convex-embedded-rev" }, async () => {
        const real = component();
        return {
          contents: await readFile(real, "utf8"),
          loader: "js",
          resolveDir: path.dirname(real),
        };
      });
    },
  };
}

/** What a device's build reads for the package's server entry: the replicated builders alone. */
function server(): Plugin {
  return {
    name: "convex-embedded-device-server",
    setup(build) {
      build.onResolve({ filter: /^@estifanos-sh\/convex-embedded\/server$/ }, async (args) => {
        const resolved = await build.resolve(DEVICE_SERVER_ENTRY, {
          kind: args.kind,
          resolveDir: args.resolveDir,
        });
        return resolved.errors.length > 0 ? undefined : { path: resolved.path };
      });
    },
  };
}

/** The deepest directory every file lies under. */
function common(files: readonly string[]): string {
  const [first = ".", ...rest] = files.map((file) => path.dirname(file));
  let held = first;
  for (const dir of rest) {
    while (path.relative(held, dir).startsWith("..")) held = path.dirname(held);
  }
  return held;
}
