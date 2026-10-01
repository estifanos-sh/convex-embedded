import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v, type GenericId, type Infer } from "convex/values";
import { describe, expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash, hashValue } from "../../src/lib/hash";
import { unbase64 } from "../../src/lib/base64";
import { Frame } from "../../src/merge/frame";
import { Token } from "../../src/merge/token";
import type { TextEditor } from "../../src/merge/editor";
import { hex } from "../../src/merge/identity";
import { Field } from "../../src/runtime/field";
import { resultHash } from "../../src/runtime/push-envelope";
import type { Runnable } from "../../src/runtime/registry";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { CommitMergeWireOp, CommitResult } from "../../src/storage/types";
import { child, component as componentApi, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { ACTOR, frame } from "../testkit/merge/requirement";
import { nativeModule, openNativeStore } from "../testkit/native";
import * as fn from "../testkit/registered";
import { temporaryPath } from "../testkit/runtime";
import { forged, text } from "../testkit/value";

/**
 * A collaborative field edited inside the application's own mutation: `ctx.db.field` edits
 * commit with the mutation as one group per field, authored by the device engine under the
 * field's writer, and the deployment's replay of the same mutation reuses that group's bytes.
 */

const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    owner: v.string(),
    body: e.text(),
    outline: e.doc(v.any()),
    votes: e.count(),
    tags: e.set(v.string()),
  }),
});

const editValidator = v.union(
  v.object({
    field: v.literal("body"),
    at: v.union(v.literal("start"), v.literal("end")),
    text: v.string(),
  }),
  v.object({ field: v.literal("votes"), delta: v.int64() }),
  v.object({ field: v.literal("tags"), add: v.boolean(), tag: v.string() }),
  v.object({ field: v.literal("outline"), key: v.string(), value: v.string() }),
);
type Edit = Infer<typeof editValidator>;

const commit = protocol("commit");
const embedded = defineEmbedded({
  component: componentApi({ protocol: { commit }, rows: { changed: child("rows/changed") } }),
  schema,
});
const { mutation } = embedded.replicated;

const docs = {
  create: mutation({
    args: {},
    handler: async (ctx) =>
      await ctx.db.insert("docs", { owner: "o", body: "", outline: {}, votes: 0, tags: [] }),
  }),
  write: mutation({
    args: { id: v.id("docs"), text: v.string() },
    handler: async (ctx, { id, text }) => {
      await ctx.db.field("docs", id, "body").insert({ at: { type: "start" }, text });
      return null;
    },
  }),
  mint: mutation({
    args: { id: v.id("docs"), text: v.string() },
    handler: async (ctx, { id, text }) => {
      const body = ctx.db.field("docs", id, "body");
      const first = await body.insert({ at: { type: "start" }, text });
      const next = await body.insert({
        at: { type: "after", anchor: { operationId: first.id, scalarOffset: 0 } },
        text: "!",
      });
      const outline = ctx.db.field("docs", id, "outline");
      const items = await outline.sequence();
      const key = await outline.assign({ key: "items", value: items });
      return { first: first.id, next: next.id, items: items.id, key };
    },
  }),
  splice: mutation({
    args: { id: v.id("docs"), index: v.number(), remove: v.number(), text: v.string() },
    handler: async (ctx, { id, index, remove, text }) => {
      const body = ctx.db.field("docs", id, "body");
      const scalars = [];
      for (let offset = 0; offset < remove; offset += 1) {
        const located = await body.locate({ index: index + offset });
        if (located === null) throw new Error("past the end");
        scalars.push({ ...located.id, count: 1 });
      }
      if (scalars.length > 0) await body.retract({ scalars });
      const before = index === 0 ? null : await body.locate({ index: index - 1 });
      if (text !== "")
        await body.insert({
          at: before === null ? { type: "start" } : { type: "after", anchor: before.id },
          text,
        });
      return null;
    },
  }),
  hide: mutation({
    args: { id: v.id("docs"), group: v.any(), visible: v.boolean() },
    handler: async (ctx, { id, group, visible }) => {
      await ctx.db
        .field("docs", id, "outline")
        .group.visibility.assign({ targetGroupId: group, visible });
      return null;
    },
  }),
  hideAndEdit: mutation({
    args: { id: v.id("docs"), group: v.any() },
    handler: async (ctx, { id, group }) => {
      const outline = ctx.db.field("docs", id, "outline");
      await outline.group.visibility.assign({ targetGroupId: group, visible: false });
      await outline.assign({ key: "b", value: "never" });
      return null;
    },
  }),
  fresh: mutation({
    args: {},
    handler: async (ctx) => {
      const id = await ctx.db.insert("docs", {
        owner: "o",
        body: "",
        outline: {},
        votes: 0,
        tags: [],
      });
      await ctx.db.field("docs", id, "body").insert({ at: { type: "start" }, text: "x" });
      return id;
    },
  }),
  mixed: mutation({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => {
      const body = ctx.db.field("docs", id, "body");
      const hello = await body.insert({ at: { type: "start" }, text: "hello" });
      await body.insert({
        at: { type: "after", anchor: { operationId: hello.id, scalarOffset: 4 } },
        text: " world",
      });
      const outline = ctx.db.field("docs", id, "outline");
      const items = await outline.sequence();
      await outline.sequence.insert({ target: items, at: { type: "start" }, value: "first" });
      await outline.assign({ key: "items", value: items });
      await ctx.db.field("docs", id, "votes").add({ delta: 3n });
      await ctx.db.field("docs", id, "tags").add({ value: "urgent" });
      await ctx.db.patch(id, { owner: "p" });
      return null;
    },
  }),
  refuse: mutation({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => {
      await ctx.db.field("docs", id, "body").insert({ at: { type: "start" }, text: "never" });
      await ctx.db.field("docs", id, "votes").add({ delta: 1n });
      await ctx.db.patch(id, { owner: "never" });
      throw new Error("refused by the application");
    },
  }),
  misnamed: mutation({
    args: { id: v.id("docs"), field: v.string() },
    handler: async (ctx, { id, field }) => {
      // A field named at runtime has no editor type; the kind the schema declares is checked.
      const edit: (table: "docs", id: GenericId<"docs">, field: string) => TextEditor =
        ctx.db.field;
      await edit("docs", id, field).insert({ at: { type: "start" }, text: "x" });
      return null;
    },
  }),
  apply: mutation({
    args: { id: v.id("docs"), edits: v.array(editValidator), fail: v.boolean() },
    handler: async (ctx, { id, edits, fail }) => {
      for (const edit of edits) {
        if (edit.field === "body")
          await ctx.db.field("docs", id, "body").insert({ at: { type: edit.at }, text: edit.text });
        if (edit.field === "votes")
          await ctx.db.field("docs", id, "votes").add({ delta: edit.delta });
        if (edit.field === "tags") {
          const tags = ctx.db.field("docs", id, "tags");
          if (edit.add) await tags.add({ value: edit.tag });
          else await tags.retract({ value: edit.tag });
        }
        if (edit.field === "outline")
          await ctx.db.field("docs", id, "outline").assign({ key: edit.key, value: edit.value });
      }
      if (fail) throw new Error("refused by the application");
      return null;
    },
  }),
  assign: mutation({
    args: { id: v.id("docs"), key: v.string(), value: v.string(), seen: v.optional(v.any()) },
    handler: async (ctx, { id, key, value, seen }) => {
      const outline = ctx.db.field("docs", id, "outline");
      if (seen !== undefined) await outline.require(seen, "operation");
      await outline.assign({ key, value });
      await ctx.db.patch(id, { owner: value });
      return null;
    },
  }),
  after: mutation({
    args: { id: v.id("docs"), anchor: v.any(), text: v.string() },
    handler: async (ctx, { id, anchor, text }) => {
      await ctx.db.field("docs", id, "body").insert({ at: { type: "after", anchor }, text });
      return null;
    },
  }),
  reread: mutation({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => {
      const before = (await ctx.db.get(id))?.body;
      const body = ctx.db.field("docs", id, "body");
      await body.insert({ at: { type: "end" }, text: "ab" });
      const middle = (await ctx.db.get(id))?.body;
      await body.insert({ at: { type: "end" }, text: "c" });
      await ctx.db.field("docs", id, "votes").add({ delta: 3n });
      await ctx.db.patch(id, { owner: "p" });
      const after = await ctx.db.get(id);
      return {
        before,
        middle,
        after: after?.body,
        votes: Number(after?.votes),
        owner: after?.owner,
      };
    },
  }),
  get: embedded.replicated.query({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
  locate: embedded.replicated.query({
    args: { id: v.id("docs"), index: v.number() },
    handler: async (ctx, { id, index }) => await ctx.db.field("docs", id, "body").locate({ index }),
  }),
};

/** A device runtime over a native store, with every commit's authored effects kept. */
async function device(name: string) {
  const store = await openNativeStore(nativeModule().Store, temporaryPath(name));
  const layout = schema.analysis.storeSchema;
  await store.setup(layout);
  const commits: CommitResult[] = [];
  const committing = store.commit.bind(store);
  store.commit = async (batch, options) => {
    const result = await committing(batch, options);
    commits.push(result);
    return result;
  };
  const runner = new LocalRunner({ docs }, store, layout);
  const id = text(await runner.mutation("docs:create", {}));
  commits.length = 0;
  return { runner, store, commits, id };
}

const groups = (ops: readonly CommitMergeWireOp[]) =>
  ops.map((op) => ({ op, frame: Frame.decode(unbase64(op.payload)) }));

describe("a mutation's edits are authored on the device", () => {
  test("each edited field commits one group, in one commit with the row write", async () => {
    const { runner, commits, id } = await device("edit_mixed.db");
    await runner.mutation("docs:mixed", { id });
    expect(commits).toHaveLength(1);
    const authored = groups(commits[0]?.mergeOps ?? []);
    expect(authored.map(({ op }) => op.field)).toEqual(["body", "outline", "votes", "tags"]);
    for (const { op, frame } of authored) {
      expect(JSON.parse(op.intentJson)).toEqual({ op: "merge", updateHash: op.hash });
      expect(op.hash).toBe(await bytesHash(frame.bytes.slice().buffer));
      expect(hex(frame.actor)).toBe(op.actorId);
    }
    // An actor writes one field: four fields, four writers.
    expect(new Set(authored.map(({ op }) => op.actorId)).size).toBe(4);
    // Two inserts into the body are one group, the second anchored in the first.
    expect(authored[0]?.frame.operations).toHaveLength(2);
    expect(await runner.query("docs:get", { id })).toMatchObject({
      owner: "p",
      body: "hello world",
      outline: { items: ["first"] },
      votes: 3,
      tags: ["urgent"],
    });
  });

  test("a field's writer authors its next group at the next counter", async () => {
    const { runner, commits, id } = await device("edit_counter.db");
    await runner.mutation("docs:write", { id, text: "a" });
    await runner.mutation("docs:write", { id, text: "b" });
    const [first, second] = commits.map((result) => groups(result.mergeOps ?? [])[0]);
    expect(second?.op.actorId).toBe(first?.op.actorId);
    expect(second?.frame.counter).toBe((first?.frame.counter ?? 0n) + 1n);
    expect(await runner.query("docs:get", { id })).toMatchObject({ body: "ba" });
  });

  test("a mutation that throws after its edits lands nothing and spends no counter", async () => {
    const { runner, commits, id } = await device("edit_refuse.db");
    await runner.mutation("docs:write", { id, text: "a" });
    await expect(runner.mutation("docs:refuse", { id })).rejects.toThrow(
      "refused by the application",
    );
    await runner.mutation("docs:write", { id, text: "b" });
    expect(commits).toHaveLength(2);
    const [first, second] = commits.map((result) => groups(result.mergeOps ?? [])[0]);
    expect(second?.frame.counter).toBe((first?.frame.counter ?? 0n) + 1n);
    expect(await runner.query("docs:get", { id })).toMatchObject({
      owner: "o",
      body: "ba",
      votes: 0,
    });
  });

  test("an edit naming a verb its field's kind does not have is refused typed", async () => {
    const { runner, id } = await device("edit_verb.db");
    await expect(runner.mutation("docs:misnamed", { id, field: "votes" })).rejects.toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
    });
    await expect(runner.mutation("docs:misnamed", { id, field: "owner" })).rejects.toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
    });
    expect(await runner.query("docs:get", { id })).toMatchObject({ body: "", votes: 0 });
  });
});

describe("a mutation reads its own edits, as Convex reads a mutation's writes", () => {
  test("a read after an edit sees the edits so far, and the committed row holds them all", async () => {
    const { runner, id } = await device("edit_reread.db");
    expect(await runner.mutation("docs:reread", { id })).toEqual({
      before: "",
      middle: "ab",
      after: "abc",
      votes: 3,
      owner: "p",
    });
    expect(await runner.mutation("docs:reread", { id })).toEqual({
      before: "abc",
      middle: "abcab",
      after: "abcabc",
      votes: 6,
      owner: "p",
    });
    expect(await runner.query("docs:get", { id })).toMatchObject({ body: "abcabc", votes: 6 });
  });
});

describe("an edit's refusal is typed and lands nothing", () => {
  test("a requirement the field no longer holds refuses the whole mutation", async () => {
    const { runner, store, commits, id } = await device("edit_require.db");
    const outline = await Field.open<unknown, "map">(store.merge, {
      table: "docs",
      rowId: id,
      field: "outline",
      kind: "doc",
    });
    const seen = await outline.observation.get({ map: null, key: "a" });
    await runner.mutation("docs:assign", { id, key: "a", value: "x" });
    const before = commits.length;
    await expect(
      runner.mutation("docs:assign", { id, key: "a", value: "y", seen }),
    ).rejects.toMatchObject({
      data: { code: "EMBEDDED_INADMISSIBLE", refusal: "requirementNotHeld" },
    });
    expect(commits).toHaveLength(before);
    expect(await runner.query("docs:get", { id })).toMatchObject({
      owner: "x",
      outline: { a: "x" },
    });
    await runner.mutation("docs:assign", { id, key: "a", value: "z" });
    const [first, second] = [commits[0], commits.at(-1)].map(
      (result) => groups(result?.mergeOps ?? [])[0]?.frame.counter,
    );
    expect(second).toBe((first ?? 0n) + 1n);
    await outline.close();
  });

  test("an anchor another row's field minted is refused as out of scope", async () => {
    const { runner, store, id } = await device("edit_scope.db");
    const other = text(await runner.mutation("docs:create", {}));
    await runner.mutation("docs:write", { id: other, text: "elsewhere" });
    const body = await Field.open<unknown, "text">(store.merge, {
      table: "docs",
      rowId: other,
      field: "body",
      kind: "text",
    });
    const page = await body.root.list({ paginationOpts: { numItems: 1, cursor: null } });
    const run = page.page[0]?.scalars[0];
    await expect(
      runner.mutation("docs:after", {
        id,
        anchor: { operationId: run?.operationId, scalarOffset: run?.scalarOffset },
        text: "x",
      }),
    ).rejects.toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: expect.stringContaining("scopeMismatch"),
    });
    expect(await runner.query("docs:get", { id })).toMatchObject({ body: "" });
    await body.close();
  });
});

describe("the deployment's replay reuses the device's group", () => {
  test("a replayed mutation commits the byte-identical groups the device authored", async () => {
    const { runner, commits, id } = await device("edit_replay.db");
    await runner.mutation("docs:mixed", { id });
    const authored = commits[0]?.mergeOps ?? [];
    const hosted = "docs:1";
    const effects = authored.map((op) => ({
      effectId: op.effectId,
      actorId: op.actorId,
      table: op.table,
      rowId: hosted,
      field: op.field,
      kind: op.kind,
      payload: unbase64(op.payload).buffer,
      hash: op.hash,
      intent: JSON.parse(op.intentJson),
    }));
    const committed = await replay(docs.mixed, { id: hosted }, effects, {
      _id: hosted,
      _creationTime: 1,
      owner: "o",
      body: "",
      outline: {},
      votes: 0,
      tags: [],
    });
    expect(committed.map((effect) => new Uint8Array(effect.payload))).toEqual(
      effects.map((effect) => new Uint8Array(effect.payload)),
    );
    expect(committed.map((effect) => effect.actorId)).toEqual(effects.map((e) => e.actorId));
  });

  test("a carried set group holding a member the schema refuses is refused before the component", async () => {
    const update = frame(
      ACTOR,
      0n,
      [],
      [
        {
          type: "setAdd",
          address: null,
          value: { kind: "object", entries: [{ key: "a", value: { kind: "string", value: "x" } }] },
        },
      ],
    ).bytes.slice().buffer;
    const hash = await bytesHash(update);
    const effect = {
      effectId: "effect:1",
      actorId: hex(ACTOR),
      table: "docs",
      rowId: "docs:1",
      field: "tags",
      kind: "set",
      payload: update,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
    await expect(
      replay(
        docs.apply,
        { id: "docs:1", edits: [{ field: "tags", add: true, tag: "t" }], fail: false },
        [effect],
        {
          _id: "docs:1",
          _creationTime: 1,
          owner: "o",
          body: "",
          outline: {},
          votes: 0,
          tags: [],
        },
      ),
    ).rejects.toMatchObject({
      data: { code: "EMBEDDED_INADMISSIBLE", refusal: "memberSchemaMismatch" },
    });
  });

  test("a replay whose handler edits a field the device did not carry is refused", async () => {
    await expect(
      replay(docs.write, { id: "docs:1", text: "x" }, [], {
        _id: "docs:1",
        _creationTime: 1,
        owner: "o",
        body: "",
        outline: {},
        votes: 0,
        tags: [],
      }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_MERGE_EFFECT" } });
  });
});

describe("a verb returns the identity it authors, as ctx.db.insert returns an id", () => {
  test("the mutation returns it at once offline, it names the committed group, and the replay returns the same", async () => {
    const { runner, store, commits, id } = await device("edit_mint.db");
    const minted = forged<Record<string, { bytes: ArrayBuffer; key: string }>>(
      await runner.mutation("docs:mint", { id, text: "hi" }),
    );
    expect(commits).toHaveLength(1);
    const [body, outline] = groups(commits[0]?.mergeOps ?? []);
    const decoded = (token: { bytes: ArrayBuffer; key: string } | undefined) =>
      token === undefined ? undefined : Token.decode(token);
    const first = decoded(minted.first);
    expect(first?.kind).toBe("operation");
    expect(first?.raw.subarray(0, 24)).toEqual(body?.frame.groupId);
    expect(first?.scope.lineage).toEqual(body?.frame.lineage);
    expect(first?.scope.epoch).toBe(body?.frame.epoch);
    expect(decoded(minted.next)?.raw.subarray(0, 24)).toEqual(body?.frame.groupId);
    expect(decoded(minted.items)?.kind).toBe("container");
    expect(decoded(minted.items)?.raw.subarray(0, 24)).toEqual(outline?.frame.groupId);
    expect(await runner.query("docs:get", { id })).toMatchObject({ body: "h!i" });

    // The hash a device pushing this mutation carries, naming the row by its hosted id.
    const args = { id: "docs:1", text: "hi" };
    const deviceHash = await resultHash(
      store,
      forged<Runnable>({
        argsJson: JSON.parse(forged<{ exportArgs(): string }>(docs.mint).exportArgs()),
        returnsJson: null,
      }),
      args,
      minted,
      "mutation-1",
      [],
      [],
      [],
      new Map([["docs", new Set(["body", "outline", "votes", "tags"])]]),
    );
    const effects = (commits[0]?.mergeOps ?? []).map((op) => ({
      effectId: op.effectId,
      actorId: op.actorId,
      table: op.table,
      rowId: "docs:1",
      field: op.field,
      kind: op.kind,
      payload: unbase64(op.payload).buffer,
      hash: op.hash,
      intent: JSON.parse(op.intentJson),
    }));
    let hostedResult: unknown;
    await replay(
      docs.mint,
      args,
      effects,
      { _id: "docs:1", _creationTime: 1, owner: "o", body: "", outline: {}, votes: 0, tags: [] },
      deviceHash,
      (result) => {
        hostedResult = result;
      },
    );
    expect(hostedResult).toEqual(minted);
  });
});

describe("locate turns an index into a position, in a mutation and a query", () => {
  test("a query locates the scalar the text renders at an index", async () => {
    const { runner, id } = await device("edit_locate_query.db");
    await runner.mutation("docs:write", { id, text: "abc" });
    const located = forged<{ id: { key: string; scalarOffset: number }; value: string } | null>(
      await runner.query("docs:locate", { id, index: 1 }),
    );
    expect(located?.value).toBe("b");
    expect(located?.id.scalarOffset).toBe(1);
    expect(located?.id.key.startsWith("cs_")).toBe(true);
    expect(await runner.query("docs:locate", { id, index: 3 })).toBeNull();
  });

  test("a mutation splices by locating what it removes and where it inserts", async () => {
    await hegel.testAsync(async (tc) => {
      const { runner, id } = await device("edit_splice.db");
      let model = "";
      const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 6 }));
      for (let step = 0; step < steps; step += 1) {
        const scalars = Array.from(model);
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
        const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
        const inserted = tc.draw(gs.text({ maxSize: 3, alphabet: "xyé" }));
        await runner.mutation("docs:splice", { id, index, remove, text: inserted });
        model = [...scalars.slice(0, index), inserted, ...scalars.slice(index + remove)].join("");
        expect(forged<{ body: string }>(await runner.query("docs:get", { id })).body).toBe(model);
      }
    }, settings(20));
  }, 300_000);
});

describe("group visibility is an editor verb", () => {
  test("a mutation hides and shows its writer's earlier group, and shares that group with no other edit", async () => {
    const { runner, store, id } = await device("edit_visibility.db");
    await runner.mutation("docs:assign", { id, key: "a", value: "x" });
    const outline = await Field.open<unknown, "map">(store.merge, {
      table: "docs",
      rowId: id,
      field: "outline",
      kind: "doc",
    });
    const page = await outline.root.operation.list({
      key: "a",
      paginationOpts: { numItems: 1, cursor: null },
    });
    const group = page.page[0]?.groupId;
    expect(group).toBeDefined();
    await runner.mutation("docs:hide", { id, group, visible: false });
    expect(await runner.query("docs:get", { id })).toMatchObject({ outline: {} });
    await runner.mutation("docs:hide", { id, group, visible: true });
    expect(await runner.query("docs:get", { id })).toMatchObject({ outline: { a: "x" } });
    await expect(runner.mutation("docs:hideAndEdit", { id, group })).rejects.toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
    });
    expect(await runner.query("docs:get", { id })).toMatchObject({ outline: { a: "x" } });
    await outline.close();
  });
});

describe("an edit needs a committed row", () => {
  test("an edit on a row inserted by the same mutation is refused typed and lands nothing", async () => {
    const { runner, commits } = await device("edit_fresh.db");
    await expect(runner.mutation("docs:fresh", {})).rejects.toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
    });
    expect(commits).toHaveLength(0);
  });
});

const word = () => gs.text({ minSize: 1, maxSize: 4, alphabet: "abc" });

function drawEdit(tc: hegel.TestCase): Edit {
  switch (tc.draw(gs.sampledFrom(["body", "votes", "tags", "outline"] as const))) {
    case "body":
      return {
        field: "body",
        at: tc.draw(gs.sampledFrom(["start", "end"] as const)),
        text: tc.draw(word()),
      };
    case "votes":
      return { field: "votes", delta: BigInt(tc.draw(gs.integers({ minValue: -9, maxValue: 9 }))) };
    case "tags":
      return { field: "tags", add: tc.draw(gs.booleans()), tag: tc.draw(word()) };
    case "outline":
      return { field: "outline", key: tc.draw(word()), value: tc.draw(word()) };
  }
}

describe("laws", () => {
  test("drawn mutations: each commits one group per field it edits, a refused one lands nothing and spends no counter, and every committed group replays byte for byte", async () => {
    await hegel.testAsync(async (tc) => {
      const { runner, commits, id } = await device("edit_law.db");
      const oracle = await device("edit_oracle.db");
      const mutations = tc.draw(gs.integers({ minValue: 1, maxValue: 6 }));
      const counters = new Map<string, bigint[]>();
      for (let at = 0; at < mutations; at += 1) {
        const edits = Array.from(
          { length: tc.draw(gs.integers({ minValue: 0, maxValue: 5 })) },
          () => drawEdit(tc),
        );
        const fail = tc.draw(gs.booleans());
        const before = commits.length;
        const ran = runner.mutation("docs:apply", { id, edits, fail });
        if (fail) {
          await expect(ran).rejects.toThrow("refused by the application");
          expect(commits.length).toBe(before);
          continue;
        }
        await ran;
        await oracle.runner.mutation("docs:apply", { id: oracle.id, edits, fail: false });
        const edited = [...new Set(edits.map((edit) => edit.field))];
        const committed = commits.slice(before).flatMap((result) => result.mergeOps ?? []);
        expect(committed.map((op) => op.field)).toEqual(edited);
        for (const { op, frame } of groups(committed)) {
          const seen = counters.get(op.field) ?? [];
          seen.push(frame.counter);
          counters.set(op.field, seen);
        }
        const replayed = await replay(
          docs.apply,
          { id: "docs:1", edits, fail: false },
          committed.map((op) => ({
            effectId: op.effectId,
            actorId: op.actorId,
            table: op.table,
            rowId: "docs:1",
            field: op.field,
            kind: op.kind,
            payload: unbase64(op.payload).buffer,
            hash: op.hash,
            intent: JSON.parse(op.intentJson),
          })),
          {
            _id: "docs:1",
            _creationTime: 1,
            owner: "o",
            body: "",
            outline: {},
            votes: 0,
            tags: [],
          },
        );
        expect(replayed.map((effect) => new Uint8Array(effect.payload))).toEqual(
          committed.map((op) => unbase64(op.payload)),
        );
      }
      for (const seen of counters.values())
        expect(seen).toEqual(seen.map((_, index) => BigInt(index)));
      const { _id, _creationTime, ...value } = forged<Record<string, unknown>>(
        await runner.query("docs:get", { id }),
      );
      const {
        _id: _oracleId,
        _creationTime: _oracleTime,
        ...expected
      } = forged<Record<string, unknown>>(await oracle.runner.query("docs:get", { id: oracle.id }));
      expect(value).toEqual(expected);
    }, settings(40));
  }, 300_000);
});

type Effect = {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: string;
  payload: ArrayBuffer;
  hash: string;
  intent: unknown;
};

/** The deployment's run of a replayed mutation, answering its component commit. */
async function replay(
  registered: unknown,
  args: Record<string, unknown>,
  effects: readonly Effect[],
  row: Record<string, unknown>,
  resultHash?: string,
  settled?: (result: unknown) => void,
): Promise<Effect[]> {
  const committed: Effect[] = [];
  const ctx = {
    auth: { getUserIdentity: async () => null },
    db: {
      get: async (_table: string, id?: string) => ((id ?? _table) === row._id ? { ...row } : null),
      patch: async () => undefined,
      normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    },
    meta: {
      getFunctionMetadata: async () => ({
        name: "docs:edit",
        componentPath: "",
        type: "mutation" as const,
        visibility: "public" as const,
      }),
      getRequestMetadata: async () => ({ requestId: "request-1" }),
    },
    scheduler: {},
    storage: {},
    runQuery: async () => [],
    runMutation: async (
      reference: unknown,
      request: { request?: { merge: Effect[]; settlement?: { result: unknown } } },
    ) => {
      if (reference !== commit) return null;
      committed.push(...(request.request?.merge ?? []));
      settled?.(request.request?.settlement?.result);
      return {
        mutationId: "mutation-1",
        outcome: "applied",
        result: null,
        inserts: [],
        schedules: [],
        uploads: [],
        revisions: [],
        merge: [],
        authoritative: [],
      };
    },
  };
  await fn.invoke(registered, ctx, {
    ...args,
    embeddedReplay: {
      replicaId: "0123456789abcdef0123456789abcdef",
      commitSeq: 1n,
      consumedSeq: 0n,
      mutationId: "mutation-1",
      replayId: "replay-1",
      logicalFingerprint: "fingerprint",
      runtime: {
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
        schemaHash: "s",
      },
      resultHash: resultHash ?? (await hashValue(null)),
      mutationTime: 1,
      randomSeed: "seed",
      reads: [],
      inserts: [],
      schedules: [],
      uploads: [],
      merge: effects,
      revisionCheckpoints: [],
      afterImages: [],
    },
  });
  return committed;
}
