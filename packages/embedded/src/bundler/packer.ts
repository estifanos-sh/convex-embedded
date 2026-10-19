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

/** The shim's root module, which the engine evaluates before any application module. */
function root(): string {
  let dir = path.dirname(fileURLToPath(import.meta.url));
  for (;;) {
    const candidate = path.join(dir, "src/device/root.ts");
    if (existsSync(candidate)) return candidate;
    const parent = path.dirname(dir);
    if (parent === dir)
      throw new EmbeddedDefinitionError(
        "The device shim's sources (src/device/root.ts) are not installed.",
      );
    dir = parent;
  }
}

/** The embedded component's `rev` module the device runs in its own engine. */
function component(): string {
  return path.join(path.dirname(path.dirname(root())), "component/local.ts");
}

/**
 * The device pack of one bundle: the application's device functions and the shim bundled as
 * Convex's runtime bundles them (`Device`), then compiled to QuickJS bytecode by the pack compiler
 * (`crates/script`, `pack`), which `CONVEX_EMBEDDED_PACKER` names. The core runs every handler from
 * it (`docs/laws/engine.md`).
 */
export class Packer {
  /** The pack compiler, built by `node scripts/build.ts script`. */
  static binary(): string {
    const named = process.env.CONVEX_EMBEDDED_PACKER;
    if (named !== undefined && named !== "") return named;
    throw new EmbeddedDefinitionError(
      "The device pack compiler is not installed: set CONVEX_EMBEDDED_PACKER to the `pack` binary `node scripts/build.ts script` builds.",
    );
  }

  /** The pack `bundle` compiles to. */
  static async pack(bundle: Bundle): Promise<Uint8Array> {
    const files: Record<string, string> = { ...bundle.modules };
    for (const [moduleId, module] of Object.entries(bundle.localModules))
      files[moduleId] = module.file;
    files["_component/embedded/rev"] = component();
    const dir = common(Object.values(files));
    const out = await mkdtemp(path.join(tmpdir(), "convex-embedded-pack-"));
    try {
      const js = path.join(out, "js");
      await new Device(root(), dir, files, [server()]).write(js);
      const packed = path.join(out, "device.pack");
      await run(Packer.binary(), [packed, DEVICE_ENTRY, js]);
      return new Uint8Array(await readFile(packed));
    } finally {
      await rm(out, { force: true, recursive: true });
    }
  }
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
