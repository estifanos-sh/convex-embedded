import { copyFile, mkdir, rm } from "node:fs/promises";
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
// Compiled straight into `out`: an Xcode build tool plugin may write nowhere else.
const placed = path.join(out, `${name}.pack`);
await rm(placed, { force: true, recursive: true });
await mkdir(out, { recursive: true });
const { pack } = await bundle.compile(undefined, placed);
if (pack === undefined) {
  console.error("pack.ts: the bundle compiled no device pack");
  process.exit(1);
}
// The pack names ICU's section but its directory never holds it: the app carries the package's own.
await copyFile(pack.icu.file, path.join(placed, pack.icu.name));
