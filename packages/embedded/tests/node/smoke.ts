import { nativeTarget } from "../config/native.ts";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { v } from "convex/values";

import type { ConvexEmbeddedClient as Client } from "../../dist/node.mjs";
import type {
  defineEmbeddedSchema as Define,
  replicatedTable as Replicated,
} from "../../dist/schema.mjs";

const {
  defineEmbeddedSchema,
  replicatedTable,
}: { defineEmbeddedSchema: typeof Define; replicatedTable: typeof Replicated } = await import(
  new URL("../../dist/schema.mjs", import.meta.url).href
);
const { ConvexEmbeddedClient }: { ConvexEmbeddedClient: typeof Client } = await import(
  new URL("../../dist/node.mjs", import.meta.url).href
);

const schema = defineEmbeddedSchema({
  messages: replicatedTable({
    body: v.string(),
  }),
});

process.env.CONVEX_EMBEDDED_NATIVE = new URL(
  `../../dist/native/${nativeTarget()}/convex-embedded.node`,
  import.meta.url,
).pathname;

const directory = mkdtempSync(join(tmpdir(), "embedded-smoke-"));
try {
  const client = new ConvexEmbeddedClient({ schema, modules: {}, path: join(directory, "store") });
  await client.open();
  await client.close();
} finally {
  rmSync(directory, { recursive: true, force: true });
}
