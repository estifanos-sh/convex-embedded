import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import { pathToFileURL } from "node:url";

import type * as Bundler from "../../embedded/src/bundler.ts";

const [root, convexDir, out, name, ...local] = process.argv.slice(2);
if (root === undefined || convexDir === undefined || out === undefined || name === undefined) {
  console.error(
    "usage: node pack.ts <app root> <convex dir> <assets dir> <name> [<device-only dir>...]",
  );
  process.exit(2);
}

// The app's own installation of the package, which carries the pack compiler beside its bundler.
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
const { pack } = await bundle.compile();
if (pack === undefined) {
  console.error("pack.ts: the bundle compiled no device pack");
  process.exit(1);
}
const placed = path.join(out, `${name}.pack`);
await rm(placed, { force: true, recursive: true });
await mkdir(out, { recursive: true });
await Promise.all([
  cp(pack.dir, placed, { recursive: true }),
  writeFile(path.join(out, `${name}.schema`), pack.schema),
  writeFile(path.join(out, `${name}.hash`), bundle.moduleGraphHash),
]);
