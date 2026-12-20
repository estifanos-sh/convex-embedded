// The notes demo as the gate's V8 replay runs it (`packages/embedded/bench/compat/replay.ts`): its device
// functions, as the embedded bundler finds them (`Bundle`, from the package's built `bundler`
// entry), and a scenario that creates a space and a page, edits, reads, pages and searches it,
// writes its blocks and tags, pins it and trashes it.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

import { build, type Plugin } from "esbuild";

import type { Application, Paths, Step } from "./replay.ts";

const SERVER = "@estifanos-sh/convex-embedded/server";
const DEVICE_SERVER = "@estifanos-sh/convex-embedded/internal/device";

/** An application's server entry as a device's build reads it (`bundler/virtual.ts`). */
const server: Plugin = {
  name: "convex-embedded-device-server",
  setup(bundler) {
    bundler.onResolve({ filter: new RegExp(`^${SERVER}$`) }, async (args) => {
      const resolved = await bundler.resolve(DEVICE_SERVER, {
        kind: args.kind,
        resolveDir: args.resolveDir,
      });
      return { path: resolved.path };
    });
  },
};

export const notes = async (paths: Paths): Promise<Application> => {
  const root = join(paths.root, "demos/notes");
  const schema = join(root, "convex/schema.ts");
  const out = join(paths.target, "compat/notes-schema.mjs");
  mkdirSync(join(paths.target, "compat"), { recursive: true });
  await build({
    entryPoints: [schema],
    bundle: true,
    format: "esm",
    platform: "node",
    outfile: out,
    logLevel: "warning",
  });
  const loaded: Record<string, unknown> = await import(pathToFileURL(out).href);
  const analysis: unknown =
    typeof loaded.default === "object" && loaded.default !== null
      ? Reflect.get(loaded.default, "analysis")
      : undefined;
  const bundler: Record<string, unknown> = await import(
    pathToFileURL(join(paths.root, "packages/embedded/dist/bundler.mjs")).href
  );
  const project = Reflect.construct(bundler.Project as new (...args: unknown[]) => object, [
    {
      analysis,
      root,
      convexDir: "convex",
      local: join(root, "local"),
    },
  ]);
  const opened: unknown = await Reflect.apply(
    Reflect.get(bundler.Bundle as object, "open"),
    bundler.Bundle,
    [project],
  );
  const modules: Record<string, string> = {};
  const listed = Reflect.get(opened as object, "modules") as Record<string, string>;
  for (const [id, file] of Object.entries(listed)) modules[id] = file;
  const local = Reflect.get(opened as object, "localModules") as Record<string, { file: string }>;
  for (const [id, module] of Object.entries(local)) modules[id] = module.file;
  // The device-only tables (`local/schema.ts`) are not in the deployed schema's export.
  const indexes = { "pins.by_page": ["page"], "recent.by_page": ["page"], "recent.by_at": ["at"] };
  return { name: "notes", dir: root, modules, schema, indexes, plugins: [server] };
};

const at = (answers: unknown[], step: number, field: string): unknown => {
  const answer = answers[step];
  return typeof answer === "object" && answer !== null ? Reflect.get(answer, field) : undefined;
};

/**
 * The notes scenario: each step's arguments drawn from the answers before it. Every replicated
 * handler checks its caller's membership, so under the stub core's `null` identity each refuses
 * `UNAUTHENTICATED`, in both engines alike.
 */
export const scenario: Step[] = [
  { name: "spaces:create", kind: "mutation", args: () => ({ kind: "shared", name: "Notes" }) },
  {
    name: "pages:create",
    kind: "mutation",
    args: (answers) => ({
      space: at(answers, 0, "space"),
      parent: null,
      after: null,
      title: "Alpha",
    }),
  },
  {
    name: "pages:editTitle",
    kind: "mutation",
    args: (answers) => ({ space: at(answers, 0, "space"), id: answers[1], title: "Alpha prime" }),
  },
  {
    name: "pages:list",
    kind: "query",
    args: (answers) => ({
      space: at(answers, 0, "space"),
      paginationOpts: { numItems: 5, cursor: null },
    }),
  },
  {
    name: "pages:search",
    kind: "query",
    args: (answers) => ({
      space: at(answers, 0, "space"),
      query: "prime",
      paginationOpts: { numItems: 5, cursor: null },
    }),
  },
  {
    name: "blocks:insert",
    kind: "mutation",
    args: (answers) => ({
      space: at(answers, 0, "space"),
      page: answers[1],
      parent: null,
      after: null,
      key: "first",
      type: "paragraph",
      props: { textAlignment: "left" },
      text: "first block",
    }),
  },
  { name: "pages:outline", kind: "query", args: (answers) => ({ id: answers[1] }) },
  {
    name: "pages:blocks",
    kind: "query",
    args: (answers) => ({ id: answers[1], paginationOpts: { numItems: 10, cursor: null } }),
  },
  {
    name: "pages:tag",
    kind: "mutation",
    args: (answers) => ({ id: answers[1], tag: " Work ", present: true }),
  },
  { name: "pages:get", kind: "query", args: (answers) => ({ id: answers[1] }) },
  { name: "local/pins:toggle", kind: "mutation", args: (answers) => ({ page: answers[1] }) },
  {
    name: "local/pins:pinned",
    kind: "query",
    args: () => ({ paginationOpts: { numItems: 5, cursor: null } }),
  },
  { name: "pages:trash", kind: "mutation", args: (answers) => ({ id: answers[1] }) },
];
