import { copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { parseArgs } from "node:util";

import { EmbeddedDefinitionError } from "../lib/error";
import { Application } from "./application";
import { Bundle } from "./bundle";
import { Inputs } from "./inputs";
import { Relays } from "./relays";

/**
 * The program the Swift and Gradle plugins run with `node` (22.12 or later) from the application's
 * own installation of the package, `dist/internal/platform.mjs`, so a native build finds the
 * application by `Application`, the rule the Vite and Metro adapters follow:
 *
 * - `sources <root>` prints the files the device pack is built from, one a line: the bundle's
 *   module graph and what the pack depends on (`Inputs`), which a build watches;
 * - `generate <root>` writes the generated files beside the functions, as the adapters do;
 * - `pack <root> <out> <name>` compiles the device pack into `<out>/<name>.pack`. Given the
 *   path of the developer's Ed25519 private key, a PKCS #8 PEM file, in the environment variable
 *   `CONVEX_EMBEDDED_SIGNING_KEY_FILE` (a path, since a build
 *   tool may write its environment to disk; the adapters' `pack.signingKey` is the PEM), it signs the pack's
 *   manifest and writes the public half to `<out>/<name>.key`, the key the host installs under.
 *
 * `--convex <dir>` and `--local <dir>` (repeated) override what is found, as an adapter's options;
 * `--relay <url>` (repeated) is a relay of an adapter's `peers.relays`, which `generate` writes into
 * the application's generated code.
 */
const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    convex: { type: "string" },
    local: { multiple: true, type: "string" },
    relay: { multiple: true, type: "string" },
  },
});
const [command, root, out, name] = positionals;
if (root === undefined)
  throw new EmbeddedDefinitionError(
    "usage: node platform.mjs sources|generate|pack <root> [<out> <name>] [--convex <dir>] [--local <dir>]...",
  );
const application = new Application({ convexDir: values.convex, local: values.local }, root);

switch (command) {
  case "sources": {
    const bundle = await Bundle.open(await application.project());
    process.stdout.write((await new Inputs(application, bundle).list()).join("\n") + "\n");
    break;
  }
  case "generate": {
    const bundle = await Bundle.open(await application.project());
    // The device bundle the compile builds imports the contract, which a fresh project lacks.
    const relays = new Relays(values.relay ?? []).urls;
    await bundle.generated.write(relays);
    await bundle.compile();
    await bundle.generated.write(relays);
    break;
  }
  case "pack": {
    if (out === undefined || name === undefined)
      throw new EmbeddedDefinitionError("usage: node platform.mjs pack <root> <out> <name>");
    const bundle = await Bundle.open(await application.project());
    // Compiled straight into `out`: an Xcode build tool plugin may write nowhere else.
    const placed = path.join(out, `${name}.pack`);
    await rm(placed, { force: true, recursive: true });
    await mkdir(out, { recursive: true });
    const signingFile = process.env.CONVEX_EMBEDDED_SIGNING_KEY_FILE || undefined;
    const signingKey = signingFile === undefined ? undefined : await readFile(signingFile, "utf8");
    const keyFile = path.join(out, `${name}.key`);
    await rm(keyFile, { force: true });
    const { pack } = await bundle.compile(signingKey, placed);
    if (pack === undefined) throw new EmbeddedDefinitionError("The bundle compiled no device pack");
    if (pack.key !== undefined) await writeFile(keyFile, pack.key);
    // The pack names ICU's section but its directory never holds it: the app carries the package's own.
    await copyFile(pack.icu.file, path.join(placed, pack.icu.name));
    break;
  }
  default:
    throw new EmbeddedDefinitionError(
      `Unknown command ${String(command)}: sources, generate or pack`,
    );
}
