import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";

import type * as Bundler from "../../../embedded/src/bundler.ts";

const [root, convexDir, ...local] = process.argv.slice(2);
if (root === undefined || convexDir === undefined) {
  console.error("usage: node generate.ts <app root> <convex dir> [<device-only dir>...]");
  process.exit(2);
}

// The app's own installation of the package, whose bundler writes the generated files.
const installed = path.dirname(
  createRequire(path.join(root, "package.json")).resolve(
    "@estifanos-sh/convex-embedded/package.json",
  ),
);
const { Bundle, Project }: typeof Bundler = await import(
  pathToFileURL(path.join(installed, "dist/bundler.mjs")).href
);
const { default: schema } = await import(
  pathToFileURL(path.join(root, convexDir, "schema.ts")).href
);

const bundle = await Bundle.open(
  new Project({
    analysis: schema.analysis,
    root,
    convexDir,
    local: local.length === 0 ? undefined : local,
  }),
);
// As the Vite and Metro adapters: the device bundle the compile builds imports the contract.
await bundle.generated.write();
await bundle.compile();
await bundle.generated.write();
