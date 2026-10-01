import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

void describe("resetting the local store", () => {
  void it("leaves the app's documents gone and the store taking writes", async () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-expo-reset-"));
    const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/node");
    const { api } = await import("../../app/convex/_generated/api.js");
    const schema = (await import("../../app/convex/schema.ts")).default;
    const documents = await import("../../app/convex/documents.ts");
    const client = new ConvexEmbeddedClient({
      modules: { documents: documents as unknown as Record<string, unknown> },
      path: join(directory, "demo.sqlite3"),
      schema,
    });
    try {
      await client.open();
      for (let count = 0; count < 3; count += 1) {
        await client.mutation(api.documents.write, {});
      }
      assert.equal((await client.query(api.documents.read, {})).length, 3);

      await Promise.all([client.reset(), client.reset()]);

      assert.deepEqual(await client.query(api.documents.read, {}), []);
      await client.mutation(api.documents.write, {});
      assert.equal((await client.query(api.documents.read, {})).length, 1);
    } finally {
      await client.close();
      rmSync(directory, { force: true, recursive: true });
    }
  });
});
