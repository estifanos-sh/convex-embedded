import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";

export async function writeFixtureFile(
  root: string,
  relative: string,
  contents: string,
): Promise<void> {
  const fullPath = path.join(root, relative);
  await mkdir(path.dirname(fullPath), { recursive: true });
  await writeFile(fullPath, contents, "utf8");
}

/** A Convex directory's schema: one replicated table with a text and a document field. */
export function fixtureSchemaSource(): string {
  return `import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  documents: replicatedTable({ body: e.doc(v.record(v.string(), v.any())), title: e.text() }),
});
`;
}

/**
 * A Convex directory's generated modules and embedded entrypoint, as the bundler evaluates
 * them: the entrypoint defines the real builders over the fixture schema.
 */
export async function writeEmbeddedEntrypoint(
  convexDir: string,
  generated?: string,
): Promise<void> {
  await writeFixtureFile(convexDir, "schema.ts", fixtureSchemaSource());
  await writeFixtureFile(
    convexDir,
    "_generated/api.ts",
    `import { anyApi, componentsGeneric } from "convex/server";
export const api = anyApi;
export const internal = anyApi;
export const components = componentsGeneric();
`,
  );
  await writeFixtureFile(
    convexDir,
    "_generated/server.ts",
    `import { actionGeneric, internalMutationGeneric, mutationGeneric, queryGeneric } from "convex/server";
export const action = actionGeneric;
export const internalMutation = internalMutationGeneric;
export const mutation = mutationGeneric;
export const query = queryGeneric;
`,
  );
  await writeFixtureFile(
    convexDir,
    "embedded.ts",
    `import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";
import { components } from "./_generated/api";
${generated === undefined ? "" : `import { embeddedManifest } from "${generated}";\n`}import schema from "./schema";

export const embedded = defineEmbedded({
  component: components.embedded,
  ${generated === undefined ? "" : "manifest: embeddedManifest,\n  "}schema,
});

export const { pull, push } = embedded;
export const { remote, replicated, revisions } = embedded;
`,
  );
}
