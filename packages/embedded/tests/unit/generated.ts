import { v } from "convex/values";
import { expect, test } from "vitest";

import { Bundle } from "../../src/bundler/bundle";
import { Generated } from "../../src/bundler/generated";
import { Project } from "../../src/bundler/project";
import {
  EMBEDDED_LOCAL_GRAPH_HASH,
  EMBEDDED_LOCAL_REFERENCE,
  Local,
  localFacade,
} from "../../src/local/internal";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { embedded } from "../testkit/schema";

test("generated contract exports schema-bound local builders without carrying the device schema", () => {
  const source = new Generated(
    { generatedPath: "/repo/convex/embedded.generated.ts", schemaPath: "/repo/convex/schema.ts" },
    { documents: { list: { kind: "query", placement: "replicated", visibility: "public" } } },
    { manifestHash: "manifest-hash", schemaSourceHash: "schema-source-hash" },
  ).render();

  expect(
    source.startsWith(
      '// @estifanos-sh/convex-embedded-generated {"manifestHash":"manifest-hash","schemaSourceHash":"schema-source-hash"}',
    ),
  ).toBe(true);
  expect(source).not.toContain("embeddedGeneratedIdentity");
  expect(source).toContain("embeddedManifest = {\n  documents: {");
  expect(source).toContain(
    'import { defineLocal } from "@estifanos-sh/convex-embedded/internal/local";',
  );
  expect(source).toContain('import schema from "./schema.js";');
  expect(source).toContain(
    "export const local: ReturnType<typeof defineLocal<typeof schema>> = defineLocal(schema);",
  );
  expect(source).not.toContain("Register");
  expect(source).not.toContain('"@estifanos-sh/convex-embedded/local"');
  expect(source).not.toContain("embeddedSchema");
  expect(source).not.toContain("runtimeStoreSchema");
  expect(source).not.toContain("localApi");
  expect(source).not.toContain("local/drafts");
  expect(source.length).toBeLessThan(2048);
});

test("generated local facades freeze an artifact-bound clone without changing the source export", () => {
  const source = {
    setup: {
      __embeddedPlacement: "local",
      handler: () => undefined,
      kind: "action",
      placement: "local",
      visibility: "internal",
    },
  };

  const facade = localFacade("local/setup", "artifact", source);

  expect(facade.setup).not.toBe(source.setup);
  expect(Object.isFrozen(facade)).toBe(true);
  expect(Object.isFrozen(facade.setup)).toBe(true);
  expect(Local.decode(facade.setup)?.[EMBEDDED_LOCAL_REFERENCE]).toBe("local/setup:setup");
  expect(Local.decode(facade.setup)?.[EMBEDDED_LOCAL_GRAPH_HASH]).toBe("artifact");
  expect(Local.decode(source.setup)?.[EMBEDDED_LOCAL_REFERENCE]).toBeUndefined();
  expect(Local.decode(source.setup)?.[EMBEDDED_LOCAL_GRAPH_HASH]).toBeUndefined();
});

test("generator atomically creates the contract needed by bundler builds", async () => {
  const schema = defineEmbeddedSchema({
    documents: replicatedTable({ title: v.string() }),
  });
  const root = await mkdtemp(path.join(tmpdir(), "embedded-generate-"));
  try {
    const convex = path.join(root, "convex");
    await mkdir(convex, { recursive: true });
    await writeEmbeddedEntrypoint(convex);
    await writeFile(
      path.join(convex, "documents.ts"),
      'import { replicated } from "./embedded";\nexport const list = replicated.query({});\n',
      "utf8",
    );
    const bundle = await Bundle.open(new Project({ analysis: embedded(schema).analysis, root }));
    await bundle.generated.write();
    const source = bundle.generated.render();

    expect(bundle.generated.path).toBe(path.join(convex, "embedded.generated.ts"));
    expect(bundle.project.schema.runtimeStoreSchema.tables.length).toBeGreaterThan(0);
    await expect(readFile(bundle.generated.path, "utf8")).resolves.toContain("embeddedManifest");
    expect(source).not.toContain("runtimeStoreSchema");
    expect(source).not.toContain("localApi");
    expect(source).not.toContain("makeFunctionReference");
    expect(source).not.toContain("type LocalReference");
    expect(source).toContain('from "@estifanos-sh/convex-embedded/internal/local"');
  } finally {
    await rm(root, { force: true, recursive: true });
  }
});
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { writeEmbeddedEntrypoint } from "../testkit/files";
import { tmpdir } from "node:os";
import path from "node:path";
