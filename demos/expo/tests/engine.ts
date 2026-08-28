import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, it, type TestContext } from "node:test";

import type { Id } from "$convex/_generated/dataModel";

import { titleFieldOptions, titleSpliceArgs } from "../src/title";

/**
 * End-to-end cover for the title path against the real embedded engine. The Expo client and this
 * Node client drive the same runtime and Rust store through different platform bindings, so a
 * splice that converges here is the same write the device performs. It needs the package's built
 * artifacts, so it reports why it skipped rather than failing a checkout that has not built them.
 */

type Harness = {
  close: () => Promise<void>;
  createDocument: () => Promise<{ _id: string; title: string }>;
  read: (id: string) => Promise<Record<string, unknown> | undefined>;
  renameDirectly: (id: string, title: string) => Promise<void>;
  bodyCapability: (id: string) => Promise<BodyCapability>;
  titleWriter: (id: string, initial: string) => { field: TitleField; live: () => string };
};

type BodyCapability = {
  digest: string;
  empty: boolean;
  field: string;
  rowId: string;
  table: string;
};

type TitleField = {
  queue: (value: string) => void;
  flush: () => void;
  settle: () => Promise<void>;
  close: () => void;
};

let harness: Harness | undefined;
let unavailable = "";
let directory = "";

before(async () => {
  try {
    directory = mkdtempSync(join(tmpdir(), "convex-embedded-expo-"));
    harness = await openHarness(join(directory, "demo.sqlite3"));
  } catch (error: unknown) {
    unavailable = error instanceof Error ? error.message : String(error);
  }
});

after(async () => {
  await harness?.close();
  if (directory) rmSync(directory, { force: true, recursive: true });
});

async function openHarness(path: string): Promise<Harness> {
  const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/node");
  const { createTextField } = await import("@estifanos-sh/convex-embedded/text");
  const { api } = await import("../../../convex/_generated/api.d.js");
  const schema = (await import("../../../convex/schema.ts")).default;
  const documents = await import("../../../convex/documents.ts");
  const client = new ConvexEmbeddedClient({
    modules: { documents: documents as unknown as Record<string, unknown> },
    path,
    schema,
  });
  await client.open();

  const rowId = (id: string): Id<"documents"> => id as Id<"documents">;

  return {
    close: async () => await client.close(),
    createDocument: async () => await client.mutation(api.documents.write, {}),
    read: async (id) => (await client.query(api.documents.read, { id: rowId(id) }))[0],
    renameDirectly: async (id, title) => {
      await client.mutation(api.documents.write, { id: rowId(id), title });
    },
    bodyCapability: async (id) => await client.query(api.documents.body, { id: rowId(id) }),
    titleWriter: (id, initial) => {
      let live = initial;
      const field = createTextField(
        titleFieldOptions({
          read: () => live,
          write: async (splice, base) => {
            const updated = await client.mutation(
              api.documents.write,
              titleSpliceArgs(rowId(id), splice, base),
            );
            live = updated.title;
            return updated;
          },
        }),
      );
      return { field, live: () => live };
    },
  };
}

function required(context: TestContext): Harness | undefined {
  if (harness) return harness;
  context.skip(`The embedded engine is unavailable in this environment: ${unavailable}`);
  return undefined;
}

async function converge(field: TitleField, value: string): Promise<void> {
  field.queue(value);
  field.flush();
  await field.settle();
}

void describe("collaborative title against the embedded engine", () => {
  void it("persists every authored title splice", async (context) => {
    const engine = required(context);
    if (!engine) return;

    const created = await engine.createDocument();
    const { field } = engine.titleWriter(created._id, created.title);
    context.after(() => field.close());

    await converge(field, "Release notes");
    assert.equal((await engine.read(created._id))?.title, "Release notes");
    await converge(field, "Release notes 🚀");
    assert.equal((await engine.read(created._id))?.title, "Release notes 🚀");
    await converge(field, "Release notes 🚀 v2");
    assert.equal((await engine.read(created._id))?.title, "Release notes 🚀 v2");
  });

  void it("refuses a title sent beside an id", async (context) => {
    const engine = required(context);
    if (!engine) return;

    const created = await engine.createDocument();
    await assert.rejects(
      engine.renameDirectly(created._id, "Renamed directly"),
      /title is create-only/,
    );
    assert.equal((await engine.read(created._id))?.title, created.title);
  });

  void it("keeps the structural body out of the metadata the screen reads", async (context) => {
    const engine = required(context);
    if (!engine) return;

    const created = await engine.createDocument();
    const row = await engine.read(created._id);

    assert.equal(row !== undefined && "body" in row, false);
    const capability = await engine.bodyCapability(created._id);
    assert.equal(capability.field, "body");
    assert.equal(capability.rowId, created._id);
    // A first-touch `e.loro()` field is empty until an application-owned LoroDoc authors into it,
    // which this demo cannot do: `client.loro` needs a real `loro-crdt` document, and Hermes has
    // no WebAssembly.
    assert.equal(capability.empty, true);
  });
});
