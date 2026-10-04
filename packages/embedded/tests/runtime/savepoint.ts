import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test, vi } from "vitest";

import { hex } from "../../src/merge/identity";
import { LocalRunner } from "../../src/runtime/runner";
import type { CommitResult } from "../../src/storage/types";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import { child, component as componentApi, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";
import { forged, text } from "../testkit/value";

vi.setConfig({ testTimeout: 600_000 });

/**
 * An app's savepoint that spans a document and its blocks, on a device: a revision of the document
 * and its blocks' values, taken in one mutation and put back in one. Whatever was edited, added
 * or reordered since, the restore leaves the document's order and every saved block's text as
 * they were, and no block added since.
 */

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.doc(v.object({ blocks: v.optional(e.list(v.id("blocks"))) })),
  }),
  blocks: replicatedTable({
    doc: v.id("documents"),
    content: e.text({ marks: true }),
  }).index("by_doc", ["doc"]),
  savedBlocks: replicatedTable({
    revId: v.string(),
    block: v.id("blocks"),
    doc: v.id("documents"),
    content: v.object({ text: v.string(), marks: v.array(v.any()) }),
  }).index("by_revId", ["revId"]),
  notes: replicatedTable({ body: e.text() }),
  cards: replicatedTable({ title: v.string(), body: e.text(), votes: e.count() }),
});
const revisions = {
  create: child<"mutation">("rev/create"),
  get: child("rev/get"),
  list: child("rev/list"),
  restore: child<"mutation">("rev/restore"),
  remove: child("rev/remove"),
};
const embedded = defineEmbedded({
  component: componentApi({
    protocol: { commit: protocol("commit") },
    rows: { changed: child("rows/changed") },
    rev: revisions,
  }),
  schema,
});
const { mutation, query } = embedded.replicated;

const documents = {
  create: mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("documents", { body: {} }),
  }),
  add: mutation({
    args: { id: v.id("documents"), text: v.string() },
    handler: async (ctx, { id, text: typed }) => {
      const document = await ctx.db.get(id);
      if (document === null) throw new Error("missing");
      const block = await ctx.db.insert("blocks", {
        doc: id,
        content: { text: typed, marks: [] },
      });
      await ctx.db.patch(id, { body: { blocks: [...(document.body.blocks ?? []), block] } });
      return block;
    },
  }),
  edit: mutation({
    args: { block: v.id("blocks"), text: v.string() },
    handler: async (ctx, { block, text: typed }) => {
      await ctx.db.patch(block, { content: { text: typed, marks: [] } });
      return null;
    },
  }),
  reverse: mutation({
    args: { id: v.id("documents") },
    handler: async (ctx, { id }) => {
      const document = await ctx.db.get(id);
      if (document === null) throw new Error("missing");
      await ctx.db.patch(id, { body: { blocks: (document.body.blocks ?? []).toReversed() } });
      return null;
    },
  }),
  get: query({
    args: { id: v.id("documents") },
    handler: async (ctx, { id }) => {
      const document = await ctx.db.get(id);
      const blocks = await ctx.db
        .query("blocks")
        .withIndex("by_doc", (q) => q.eq("doc", id))
        .collect();
      return {
        order: document?.body.blocks ?? [],
        texts: Object.fromEntries(blocks.map((block) => [block._id, block.content.text])),
      };
    },
  }),
};
const rev = {
  create: mutation({
    args: { id: v.id("documents") },
    handler: async (ctx, { id }) => {
      const document = await ctx.db.get(id);
      if (document === null) throw new Error("missing");
      const { _id, _creationTime, ...value } = document;
      const { revId } = forged<{ revId: string }>(
        await ctx.runMutation(revisions.create, {
          table: "documents",
          rowId: id,
          value,
          deleted: false,
        }),
      );
      const blocks = await ctx.db
        .query("blocks")
        .withIndex("by_doc", (q) => q.eq("doc", id))
        .collect();
      for (const block of blocks)
        await ctx.db.insert("savedBlocks", {
          revId,
          block: block._id,
          doc: id,
          content: block.content,
        });
      return { revId };
    },
  }),
  restore: mutation({
    args: { id: v.id("documents"), revId: v.string() },
    handler: async (ctx, { id, revId }) => {
      const revision = forged<{ value: Record<string, unknown> }>(
        await ctx.runMutation(revisions.restore, { table: "documents", rowId: id, revId }),
      );
      await ctx.db.replace(id, forged(revision.value));
      const saved = await ctx.db
        .query("savedBlocks")
        .withIndex("by_revId", (q) => q.eq("revId", revId))
        .collect();
      const kept = new Set<string>();
      for (const { block, doc, content } of saved) {
        kept.add(block);
        if ((await ctx.db.get(block)) !== null) await ctx.db.replace(block, { doc, content });
      }
      const blocks = await ctx.db
        .query("blocks")
        .withIndex("by_doc", (q) => q.eq("doc", id))
        .collect();
      for (const block of blocks) if (!kept.has(block._id)) await ctx.db.delete(block._id);
      return null;
    },
  }),
};

const notes = {
  create: mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("notes", { body: "" }),
  }),
  write: mutation({
    args: { id: v.id("notes"), body: v.string(), save: v.boolean() },
    handler: async (ctx, { id, body, save }) => {
      await ctx.db.patch(id, { body });
      if (!save) return null;
      const note = await ctx.db.get(id);
      if (note === null) throw new Error("missing");
      const { revId } = forged<{ revId: string }>(
        await ctx.runMutation(revisions.create, {
          table: "notes",
          rowId: id,
          value: { body: note.body },
          deleted: false,
        }),
      );
      return revId;
    },
  }),
  restore: mutation({
    args: { id: v.id("notes"), revId: v.string() },
    handler: async (ctx, { id, revId }) => {
      const revision = forged<{ value: Record<string, unknown> }>(
        await ctx.runMutation(revisions.restore, { table: "notes", rowId: id, revId }),
      );
      await ctx.db.replace(id, forged(revision.value));
      return null;
    },
  }),
  get: query({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => (await ctx.db.get(id))?.body ?? null,
  }),
};

const cards = {
  create: mutation({
    args: {},
    handler: async (ctx) => await ctx.db.insert("cards", { title: "", body: "", votes: 0 }),
  }),
  write: mutation({
    args: { id: v.id("cards"), title: v.string(), body: v.string(), votes: v.number() },
    handler: async (ctx, { id, ...value }) => {
      await ctx.db.patch(id, value);
      return null;
    },
  }),
  get: query({
    args: { id: v.id("cards") },
    handler: async (ctx, { id }) => {
      const card = await ctx.db.get(id);
      return card === null ? null : { title: card.title, body: card.body, votes: card.votes };
    },
  }),
};
const saves = embedded.revisions("cards");

type Held = { order: string[]; texts: Record<string, string> };
type Card = { title: string; body: string; votes: number };

async function device(name: string) {
  const store = await openNativeStore(nativeModule().Store, temporaryPath(name));
  await store.setup(schema.runtime);
  const commits: CommitResult[] = [];
  const committing = store.commit.bind(store);
  store.commit = async (batch, options) => {
    const result = await committing(batch, options);
    commits.push(result);
    return result;
  };
  const runner = new LocalRunner({ documents, rev, notes, cards, saves }, store, schema.runtime);
  return { runner, store, commits };
}

const drawCard = (tc: hegel.TestCase): Card => ({
  title: tc.draw(gs.text({ alphabet: "xyz", maxSize: 4 })),
  body: tc.draw(gs.text({ alphabet: "abc ", maxSize: 6 })),
  votes: tc.draw(gs.integers({ minValue: -5, maxValue: 5 })),
});

const word = gs.text({ alphabet: "abcdef ", minSize: 1, maxSize: 6 });

test("a savepoint spanning a document's blocks puts back its order and every captured block's text, and drops blocks added since", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const { runner, store } = await device(`savepoint_${run}`);
    try {
      const id = text(await runner.mutation("documents:create", {}));
      for (let count = tc.draw(gs.integers({ minValue: 0, maxValue: 4 })); count > 0; count -= 1)
        await runner.mutation("documents:add", { id, text: tc.draw(word) });
      const saved = forged<Held>(await runner.query("documents:get", { id }));
      const revision = forged<{ revId: string }>(await runner.mutation("rev:create", { id }));
      for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 5 })); step > 0; step -= 1) {
        const held = forged<Held>(await runner.query("documents:get", { id }));
        const action = tc.draw(gs.sampledFrom(["add", "edit", "reverse"] as const));
        const target =
          held.order[
            tc.draw(gs.integers({ minValue: 0, maxValue: 8 })) % Math.max(held.order.length, 1)
          ];
        if (action === "add" || target === undefined)
          await runner.mutation("documents:add", { id, text: tc.draw(word) });
        else if (action === "edit")
          await runner.mutation("documents:edit", { block: target, text: tc.draw(word) });
        else await runner.mutation("documents:reverse", { id });
      }
      await runner.mutation("rev:restore", { id, revId: revision.revId });
      expect(forged<Held>(await runner.query("documents:get", { id }))).toEqual(saved);
    } finally {
      await store.close();
    }
  }, settings(15));
});

test("a savepoint taken in a mutation holds that mutation's own collaborative writes, as a read there does", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const { runner, store } = await device(`savepoint_own_${run}`);
    try {
      const id = text(await runner.mutation("notes:create", {}));
      const saved = new Map<string, string>();
      for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step > 0; step -= 1) {
        const body = tc.draw(gs.text({ alphabet: "abc ", maxSize: 6 }));
        const save = tc.draw(gs.booleans());
        const revId = await runner.mutation("notes:write", { id, body, save });
        if (save) saved.set(text(revId), body);
      }
      for (const [revId, body] of saved) {
        await runner.mutation("notes:restore", { id, revId });
        expect(await runner.query("notes:get", { id })).toBe(body);
      }
    } finally {
      await store.close();
    }
  }, settings(20));
});

/**
 * A savepoint holds its row's values, collaborative ones included, and its restore writes them back
 * with a patch: each collaborative value is diffed against the field as it stands, so the field
 * keeps its history and only a field whose value moved authors a group.
 */
test("a savepoint restore patches its values over the row, each field keeping its history", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const { runner, store, commits } = await device(`savepoint_patch_${run}`);
    try {
      const id = text(await runner.mutation("cards:create", {}));
      for (let count = tc.draw(gs.integers({ minValue: 0, maxValue: 3 })); count > 0; count -= 1)
        await runner.mutation("cards:write", { id, ...drawCard(tc) });
      const saved = forged<Card>(await runner.query("cards:get", { id }));
      const { revId } = forged<{ revId: string }>(await runner.mutation("saves:create", { id }));
      for (let count = tc.draw(gs.integers({ minValue: 0, maxValue: 3 })); count > 0; count -= 1)
        await runner.mutation("cards:write", { id, ...drawCard(tc) });
      const before = forged<Card>(await runner.query("cards:get", { id }));
      // A restore is a write on the field as it stands: each keeps its lineage and moves forward
      // from the version it held, never back to a history of its own.
      const held = async () =>
        await Promise.all(
          (["body", "votes"] as const).map(async (field) => {
            const at = { table: "cards", rowId: id, field };
            const manifest = await store.merge.manifest.read(at);
            const writer = await store.merge.writer.read(at, field === "body" ? "text" : "count");
            return { version: manifest?.version ?? 0, lineage: hex(writer.lineage) };
          }),
        );
      const prior = await held();
      commits.length = 0;
      await runner.mutation("saves:restore", { id, revId });
      expect(forged<Card>(await runner.query("cards:get", { id }))).toEqual(saved);
      const after = await held();
      for (const [index, field] of after.entries()) {
        expect(field.lineage).toBe(prior[index]?.lineage);
        expect(field.version).toBeGreaterThanOrEqual(prior[index]?.version ?? 0);
      }
      const moved = (["body", "votes"] as const).filter((field) => before[field] !== saved[field]);
      expect(
        [
          ...new Set(commits.flatMap((commit) => (commit.mergeOps ?? []).map((op) => op.field))),
        ].toSorted(),
      ).toEqual(moved.toSorted());
    } finally {
      await store.close();
    }
  }, settings(20));
});

/**
 * The Empty law on a device: a savepoint taken before its fields were ever written names them
 * empty, and restoring it empties them, after which they edit as any field does.
 */
test("a savepoint of fields never written restores them empty, and they edit after it", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const { runner, store } = await device(`savepoint_empty_${run}`);
    try {
      const id = text(await runner.mutation("cards:create", {}));
      const { revId } = forged<{ revId: string }>(await runner.mutation("saves:create", { id }));
      await runner.mutation("cards:write", {
        id,
        title: "t",
        body: tc.draw(gs.text({ alphabet: "abc", minSize: 1, maxSize: 6 })),
        votes: tc.draw(gs.integers({ minValue: 1, maxValue: 5 })),
      });
      await runner.mutation("saves:restore", { id, revId });
      expect(await runner.query("cards:get", { id })).toEqual({ title: "", body: "", votes: 0 });
      const later = drawCard(tc);
      await runner.mutation("cards:write", { id, ...later });
      expect(await runner.query("cards:get", { id })).toEqual(later);
    } finally {
      await store.close();
    }
  }, settings(20));
});
