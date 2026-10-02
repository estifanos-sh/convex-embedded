import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, it } from "node:test";

import type { Id } from "$convex/_generated/dataModel";

import type { Title } from "../../app/lib/title";

type Harness = {
  close: () => Promise<void>;
  createDocument: () => Promise<{ _id: string; title: string }>;
  read: (id: string) => Promise<Record<string, unknown> | undefined>;
  renameDirectly: (id: string, title: string) => Promise<void>;
  outline: (id: string) => Promise<string[]>;
  title: (id: string, failing?: number) => Promise<{ title: Title; close: () => Promise<void> }>;
};

let harness: Harness | undefined;
let directory = "";

before(async () => {
  directory = mkdtempSync(join(tmpdir(), "convex-embedded-expo-"));
  harness = await openHarness(join(directory, "demo.sqlite3"));
});

after(async () => {
  await harness?.close();
  if (directory) rmSync(directory, { force: true, recursive: true });
});

async function openHarness(path: string): Promise<Harness> {
  const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/node");
  const { Title } = await import("../../app/lib/title");
  const { api } = await import("../../app/convex/_generated/api.js");
  const schema = (await import("../../app/convex/schema.ts")).default;
  const documents = await import("../../app/convex/documents.ts");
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
    outline: async (id) => await client.query(api.documents.outline, { id: rowId(id) }),
    // As the screen opens one: seeded with the title it read, its first `failing` edits refused.
    title: async (id, failing = 0) => {
      let refusals = failing;
      const read = (await client.query(api.documents.read, { id: rowId(id) }))[0];
      const title = new Title(async (edit) => {
        if (refusals > 0) {
          refusals -= 1;
          throw new Error("offline");
        }
        await client.mutation(api.documents.editTitle, { id: rowId(id), ...edit });
      }, read?.title ?? "");
      return { title, close: async () => undefined };
    },
  };
}

function required(): Harness {
  if (!harness) throw new Error("The embedded engine did not open.");
  return harness;
}

void describe("collaborative title against the embedded engine", () => {
  void it("persists every authored title edit", async (context) => {
    const engine = required();

    const created = await engine.createDocument();
    const { title, close } = await engine.title(created._id);
    context.after(close);

    for (const value of ["Release notes", "Release notes 🚀", "Release 🚀 v2", ""]) {
      await title.write(value);
      assert.equal((await engine.read(created._id))?.title, value);
    }
  });

  void it("settles writes made while one is in flight on the latest value", async (context) => {
    const engine = required();

    const created = await engine.createDocument();
    const { title, close } = await engine.title(created._id);
    context.after(close);

    const first = title.write("Dr");
    const last = title.write("Draft two");
    assert.equal(title.pending, true);
    await Promise.all([first, last]);
    assert.equal(title.pending, false);
    assert.equal((await engine.read(created._id))?.title, "Draft two");
  });

  void it("keeps an edit another writer made while the draft was stale", async (context) => {
    const engine = required();

    const created = await engine.createDocument();
    const ours = await engine.title(created._id);
    const theirs = await engine.title(created._id);
    context.after(ours.close);
    context.after(theirs.close);
    await ours.title.write("Hello");
    await theirs.title.write("Hello!", "Hello");
    await ours.title.write("Hey", "Hello");
    assert.equal((await engine.read(created._id))?.title, "Hey!");
  });

  void it("keeps an edit another writer made that the screen never read", async (context) => {
    const engine = required();

    const created = await engine.createDocument();
    const ours = await engine.title(created._id);
    context.after(ours.close);
    await ours.title.type("Hello");
    const theirs = await engine.title(created._id);
    context.after(theirs.close);
    await theirs.title.type("Hello!");
    await ours.title.type("Hey");
    assert.equal((await engine.read(created._id))?.title, "Hey!");
  });

  void it("retries a refused title from the text it was typed over", async (context) => {
    const engine = required();

    const created = await engine.createDocument();
    const ours = await engine.title(created._id, 1);
    context.after(ours.close);
    const theirs = await engine.title(created._id);
    context.after(theirs.close);
    await assert.rejects(ours.title.type("Hey"), /offline/);
    await theirs.title.type(`${created.title}!`);
    ours.title.read(`${created.title}!`);
    assert.equal(ours.title.draft, "Hey");
    await ours.title.type(ours.title.draft);
    assert.equal((await engine.read(created._id))?.title, "Hey!");
  });

  void it("surfaces a failed write instead of reporting the title as saved", async () => {
    const engine = required();

    const created = await engine.createDocument();
    const { title } = await engine.title(created._id, 1);

    await assert.rejects(title.type("Hi"), /offline/);
    assert.equal(title.pending, false);
  });

  void it("refuses a title sent beside an id", async () => {
    const engine = required();

    const created = await engine.createDocument();
    await assert.rejects(
      engine.renameDirectly(created._id, "Renamed directly"),
      /title is create-only/,
    );
    assert.equal((await engine.read(created._id))?.title, created.title);
  });

  void it("keeps the structural body out of the metadata the screen reads", async () => {
    const engine = required();

    const created = await engine.createDocument();
    const row = await engine.read(created._id);

    assert.equal(row !== undefined && "body" in row, false);
    // The body is its block rows, read in the order the document lists them: a new one is empty.
    assert.deepEqual(await engine.outline(created._id), []);
  });
});
