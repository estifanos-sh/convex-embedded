import { copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { parseArgs } from "node:util";

import { EmbeddedDefinitionError } from "../lib/error";
import { Application } from "./application";
import { Bundle } from "./bundle";
import { Inputs } from "./inputs";
import type { Invoked } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Secret } from "../../../../docs/spec/runtime/pack/signature.yaml";

/** {@link Invoked} {@link Secret} */
const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    convex: { type: "string" },
    local: { multiple: true, type: "string" },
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
    // docs/spec/runtime/bundler.yaml, Compiled
    await bundle.generated.write();
    await bundle.compile();
    await bundle.generated.write();
    break;
  }
  case "pack": {
    if (out === undefined || name === undefined)
      throw new EmbeddedDefinitionError("usage: node platform.mjs pack <root> <out> <name>");
    const bundle = await Bundle.open(await application.project());
    // docs/spec/runtime/bundler.yaml, Invoked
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
    // docs/spec/runtime/bundler.yaml, Compiled
    await copyFile(pack.icu.file, path.join(placed, pack.icu.name));
    break;
  }
  default:
    throw new EmbeddedDefinitionError(
      `Unknown command ${String(command)}: sources, generate or pack`,
    );
}
