// The notes demo as the gate's V8 replay runs it (`packages/embedded/bench/compat/replay.ts`): its device
// functions, as the embedded bundler finds them (`Bundle`, from the package's built `bundler`
// entry), and a scenario that writes, edits, reads, pages, searches and deletes documents,
// their bodies, likes, tags and pins.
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
      generatedPath: "embedded.generated.ts",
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
  const indexes = { "pins.by_documentId": ["documentId"] };
  return { name: "notes", dir: root, modules, schema, indexes, plugins: [server] };
};

const at = (answers: unknown[], step: number, field: string): unknown => {
  const answer = answers[step];
  return typeof answer === "object" && answer !== null ? Reflect.get(answer, field) : undefined;
};

/** The notes scenario: each step's arguments drawn from the answers before it. */
export const scenario: Step[] = [
  {
    name: "documents:write",
    kind: "mutation",
    args: () => ({ slug: "alpha", title: "Alpha", updatedAt: 1 }),
  },
  {
    name: "documents:write",
    kind: "mutation",
    args: () => ({ slug: "beta", title: "Beta notes", updatedAt: 2 }),
  },
  {
    name: "documents:editTitle",
    kind: "mutation",
    args: (answers) => ({ id: at(answers, 0, "_id"), base: "Alpha", next: "Alpha prime" }),
  },
  {
    name: "documents:write",
    kind: "mutation",
    args: (answers) => ({
      id: at(answers, 1, "_id"),
      splices: [{ index: 0, delete: 4, insert: "Gamma" }],
    }),
  },
  { name: "documents:read", kind: "query", args: () => ({}) },
  { name: "documents:read", kind: "query", args: (answers) => ({ id: at(answers, 0, "_id") }) },
  { name: "documents:read", kind: "query", args: () => ({ slug: "beta" }) },
  { name: "documents:read", kind: "query", args: () => ({ prefix: "a", limit: 5 }) },
  {
    name: "documents:list",
    kind: "query",
    args: () => ({ paginationOpts: { numItems: 1, cursor: null } }),
  },
  {
    name: "documents:search",
    kind: "query",
    args: () => ({ query: "prime", paginationOpts: { numItems: 5, cursor: null } }),
  },
  {
    name: "documents:saveBody",
    kind: "mutation",
    args: (answers) => ({
      id: at(answers, 0, "_id"),
      base: [],
      removed: [],
      blocks: [
        {
          key: "a",
          type: "paragraph",
          props: { textAlignment: "left" },
          content: { text: "first block", marks: [] },
          children: [],
        },
        {
          key: "b",
          type: "heading",
          props: { level: 2 },
          content: { text: "second", marks: [] },
          children: [],
        },
      ],
    }),
  },
  { name: "documents:outline", kind: "query", args: (answers) => ({ id: at(answers, 0, "_id") }) },
  {
    name: "documents:blocks",
    kind: "query",
    args: (answers) => ({
      id: at(answers, 0, "_id"),
      paginationOpts: { numItems: 10, cursor: null },
    }),
  },
  {
    name: "meta:updateLikes",
    kind: "mutation",
    args: (answers) => ({ id: at(answers, 0, "_id"), delta: 1 }),
  },
  {
    name: "meta:updateTags",
    kind: "mutation",
    args: (answers) => ({ id: at(answers, 0, "_id"), tag: " Work ", present: true }),
  },
  { name: "meta:get", kind: "query", args: (answers) => ({ id: at(answers, 0, "_id") }) },
  {
    name: "local/pins:toggle",
    kind: "mutation",
    args: (answers) => ({ documentId: at(answers, 1, "_id") }),
  },
  { name: "local/pins:pinned", kind: "query", args: () => ({}) },
  { name: "documents:del", kind: "mutation", args: (answers) => ({ id: at(answers, 1, "_id") }) },
  { name: "documents:read", kind: "query", args: () => ({}) },
  {
    name: "documents:write",
    kind: "mutation",
    args: (answers) => ({ id: at(answers, 0, "_id"), title: "refused" }),
  },
];
