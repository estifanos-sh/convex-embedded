import { expect, test } from "vitest";

import { Generated } from "../../src/bundler/generated";
import {
  EMBEDDED_LOCAL_GRAPH_HASH,
  EMBEDDED_LOCAL_REFERENCE,
  Local,
  localFacade,
} from "../../src/local/internal";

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
