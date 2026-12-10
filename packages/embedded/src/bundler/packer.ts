import { execFile } from "node:child_process";
import { createHash, createPrivateKey, type KeyObject } from "node:crypto";
import { copyFile, mkdtemp, readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { promisify } from "node:util";

import type { Plugin } from "esbuild";

import { EmbeddedDefinitionError } from "../lib/error";
import { ICU_DATA } from "../lib/icu";
import { packaged } from "../lib/packaged";
import { record } from "../lib/record";
import { Writer } from "../lib/writer";
import { writeSchema } from "../storage/call";
import { encodeSchema } from "../storage/shape";
import { RuntimeSchema } from "../schema/runtime";
import type { Bundle, EmbeddedFunctionManifest } from "./bundle";
import { Contexts } from "./contexts";
import { CURRENT_RUNTIME_CONTRACT_ID } from "./contract";
import { DEVICE_ENTRY, Device } from "./device";
import type { Registration } from "./evaluate";
import { DEVICE_SERVER_ENTRY } from "./virtual";
import type { Owned } from "../../../../docs/spec/runtime/handlers.yaml";
import type { Signed } from "../../../../docs/spec/runtime/pack/signature.yaml";
import type { Signed as SignedSealed } from "../../../../docs/spec/fields/sealed.yaml";

const run = promisify(execFile);

/** The target a platform package of this process's platform is named by. */
function target(): string {
  const { arch, platform } = process;
  if (platform !== "linux") return `${platform}-${arch}`;
  const header = record(record(process.report.getReport())?.header);
  return `linux-${arch}-${header?.glibcVersionRuntime ? "gnu" : "musl"}`;
}

/** The shim's root module, which the engine evaluates before any application module. */
function root(): string {
  const found = packaged("runtime/root.mjs");
  if (found === undefined)
    throw new EmbeddedDefinitionError(
      "The device shim (dist/runtime/root.mjs) is not part of this installation of the package.",
    );
  return found;
}

/** The ICU data the package carries, which every pack's `icu` section is. */
function icu(): string {
  const found = packaged("icu", "icu.dat");
  if (found === undefined)
    throw new EmbeddedDefinitionError(
      "The ICU data (dist/icu/icu.dat) is not part of this installation of the package; run `node tools/build.ts icu` in a checkout.",
    );
  return found;
}

/** The embedded component's `rev` module the device runs in its own engine. */
function component(): string {
  const found = packaged("runtime/rev.mjs");
  if (found === undefined)
    throw new EmbeddedDefinitionError(
      "The embedded component's device module (dist/runtime/rev.mjs) is not part of this installation of the package.",
    );
  return found;
}

/**
 * A device's installed pack as the packer wrote it (`crates/pack`, `manifest.rs`): the directory
 * holding its `manifest` beside each section's `<digest>.sec` but ICU's, and the files a host places
 * where it cannot read that directory.
 */
export interface Packed {
  readonly dir: string;
  /** The SHA-256 of the manifest's bytes in hexadecimal, which names the pack. */
  readonly digest: string;
  /** The manifest's name among `files`: its own digest, so a placed manifest is never stale. */
  readonly root: string;
  /**
   * Every section but ICU's, then the manifest, each by the name a host places it under, with its
   * file in `dir` (the manifest's under its digest name beside it) and its length.
   */
  readonly files: Record<string, { readonly file: string; readonly size: number }>;
  /**
   * ICU's section: the package's own data `file`, which a host places under `name` and which is
   * never copied into `dir`, so no application's tree holds one.
   */
  readonly icu: { readonly name: string; readonly file: string };
  /**
   * The public half of the key the manifest is signed with, 64 hexadecimal digits, which the build
   * writes into the application's code for every pack it installs to be verified under; none for
   * a pack built without a key.
   */
  readonly key?: string;
}

/**
 * The device pack of one bundle: the application's device functions and the shim bundled as
 * Convex's runtime bundles them (`Device`), then compiled to QuickJS bytecode by the pack compiler
 * (`crates/runtime`, `pack`), which writes the installed pack: the `app` section (the functions and
 * the store's encoded schema), the `shim` section, and the manifest naming them and the `icu`
 * section (the package's ICU data, which the directory never holds) with the module graph and
 * schema hashes. The compiler ships beside the Node addon in the platform package
 * (`@estifanos-sh/convex-embedded-<target>/pack`); `CONVEX_EMBEDDED_PACKER`, an absolute path,
 * names another build of it. The core runs every handler from the pack
 * ({@link Owned}).
 */
export class Packer {
  /** The pack compiler this platform's package carries, or the one the operator named. */
  static binary(): string {
    const named = process.env.CONVEX_EMBEDDED_PACKER;
    if (named !== undefined && named !== "") return named;
    const platform = `@estifanos-sh/convex-embedded-${target()}`;
    const name = process.platform === "win32" ? "pack.exe" : "pack";
    try {
      return process
        .getBuiltinModule("node:module")
        .createRequire(import.meta.url)
        .resolve(`${platform}/${name}`);
    } catch {
      throw new EmbeddedDefinitionError(
        `The pack compiler for ${target()} ships in ${platform}, an optional dependency of @estifanos-sh/convex-embedded installed at the same version: install it (an install that omits optional dependencies skips it), set CONVEX_EMBEDDED_PACKER to an absolute path to one, or run \`node tools/build.ts packer\` in a checkout to build it.`,
      );
    }
  }

  /**
   * The pack `bundle` compiles to, written to the directory `dir`, its manifest signed with
   * `signingKey` when one is given ({@link Signed}), which a schema with a sealed field requires
   * ({@link SignedSealed}).
   */
  static async pack(
    bundle: Bundle,
    node: Readonly<Record<string, readonly string[]>>,
    dir: string,
    signingKey?: string,
  ): Promise<Packed> {
    const sealed = Object.keys(bundle.project.analysis.placements.sealed);
    if (signingKey === undefined && sealed.length > 0)
      throw new EmbeddedDefinitionError(
        `A schema with a sealed field (in ${sealed.join(", ")}) is built with \`pack: { signingKey }\`: a device's local functions read its plaintext, so its packs are signed.`,
      );
    const signing = signingKey === undefined ? undefined : Packer.#signing(signingKey);
    const seed = signing?.seed;
    const schema = new RuntimeSchema(bundle.project.analysis.storeSchema);
    if (schema.hash === undefined)
      throw new EmbeddedDefinitionError("A device pack requires the store schema's hash.");
    const files: Record<string, string> = { ...bundle.modules };
    for (const [moduleId, module] of Object.entries(bundle.localModules))
      files[moduleId] = module.file;
    const functions = common(Object.values(files));
    files[REV_ID] = path.join(functions, REV_FILE);
    const encoded = new Writer();
    writeSchema(encoded, encodeSchema(schema));
    const store = encoded.finish();
    const data = icu();
    const out = await mkdtemp(path.join(tmpdir(), "convex-embedded-pack-"));
    try {
      const js = path.join(out, "js");
      const plugins = [server(), rev(path.join(functions, REV_FILE))];
      const { convexDir, transportDir } = bundle.project;
      const held = {
        functions: hosted(bundle.manifest, node),
        tables: bundle.project.analysis.placements.remoteTables,
        contexts: (await Contexts.open(convexDir, transportDir, new Set(Object.keys(node)))).reads,
      };
      await new Device(root(), functions, files, plugins, held).write(js);
      await writeFile(path.join(out, "schema"), store);
      const key = path.join(out, "key");
      if (seed !== undefined) await writeFile(key, seed, { mode: 0o600 });
      await run(Packer.binary(), [
        dir,
        DEVICE_ENTRY,
        js,
        data,
        bundle.moduleGraphHash,
        schema.hash,
        path.join(out, "schema"),
        ...(seed === undefined ? [] : [key]),
      ]);
    } finally {
      await rm(out, { force: true, recursive: true });
    }
    const manifest = await readFile(path.join(dir, "manifest"));
    if (`sha256:${manifest.subarray(0, 32).toString("hex")}` !== CURRENT_RUNTIME_CONTRACT_ID)
      throw new EmbeddedDefinitionError(
        `The pack compiler (${Packer.binary()}) was built for another engine than this package's; run \`node tools/build.ts packer\` in a checkout to rebuild it.`,
      );
    const digest = createHash("sha256").update(manifest).digest("hex");
    const named = `${digest}.manifest`;
    const placed: Packed["files"] = {};
    for (const file of await readdir(dir)) {
      if (file.endsWith(".manifest") && file !== named) await rm(path.join(dir, file));
      if (file.endsWith(".sec")) {
        const at = path.join(dir, file);
        placed[file] = { file: at, size: (await stat(at)).size };
      }
    }
    await copyFile(path.join(dir, "manifest"), path.join(dir, named));
    await writeFile(path.join(dir, ".gitignore"), "*\n");
    placed[named] = { file: path.join(dir, named), size: manifest.length };
    return {
      dir,
      digest,
      root: named,
      files: placed,
      icu: { name: ICU_DATA.file, file: data },
      ...(signing === undefined ? {} : { key: signing.key }),
    };
  }

  /**
   * The 32-byte seed of the Ed25519 private key `signingKey` spells as PKCS #8 PEM, and its public
   * half in hexadecimal.
   */
  static #signing(this: void, signingKey: string): { seed: Uint8Array; key: string } {
    const key = Packer.#key(signingKey);
    const { d, x } = key.export({ format: "jwk" });
    if (key.asymmetricKeyType !== "ed25519" || d === undefined || x === undefined)
      throw new EmbeddedDefinitionError(
        `The pack's signingKey is a ${key.asymmetricKeyType ?? "secret"} key; packs are signed with Ed25519.`,
      );
    return {
      seed: Buffer.from(d, "base64url"),
      key: Buffer.from(x, "base64url").toString("hex"),
    };
  }

  static #key(this: void, signingKey: string): KeyObject {
    try {
      return createPrivateKey(signingKey);
    } catch {
      throw new EmbeddedDefinitionError(
        "The pack's signingKey is no private key: pass an Ed25519 key as PKCS #8 PEM, as `openssl genpkey -algorithm ed25519` writes it.",
      );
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

/**
 * What a device's build reads for the package's server entry and for the entry a module's
 * generated builders import: the replicated builders alone.
 */
function server(): Plugin {
  return {
    name: "convex-embedded-device-server",
    setup(build) {
      // `SERVER_ENTRY` and `MODULE_ENTRY`.
      const filter = /^@estifanos-sh\/convex-embedded\/(?:server|internal\/replicated)$/;
      build.onResolve({ filter }, async (args) => {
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

/** The deployment's functions by Convex path; a `"use node"` module defines actions alone. */
function hosted(
  manifest: EmbeddedFunctionManifest,
  node: Readonly<Record<string, readonly string[]>>,
): Record<string, Registration["kind"]> {
  const named: Record<string, Registration["kind"]> = {};
  const spelled = (moduleId: string, name: string) =>
    name === "default" ? moduleId : `${moduleId}:${name}`;
  for (const [moduleId, registrations] of Object.entries(manifest))
    for (const [name, { kind, placement }] of Object.entries(registrations))
      if (placement === "remote") named[spelled(moduleId, name)] = kind;
  for (const [moduleId, names] of Object.entries(node))
    for (const name of names) named[spelled(moduleId, name)] = "action";
  return named;
}
