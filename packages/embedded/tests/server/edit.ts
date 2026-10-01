import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { Fields } from "../../src/component/merge/field";
import { LEAF_BYTES } from "../../src/component/merge/tree";
import type { GroupId, OperationId, ScalarSelector } from "../../src/merge/binding";
import type { LocatedScalar } from "../../src/merge/editor";
import { hex, hostedWriter } from "../../src/merge/identity";
import { Token } from "../../src/merge/token";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host, type Address } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { Job, jobComponent } from "../testkit/job";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";
import { Typist, grow } from "../testkit/typist";

vi.setConfig({ testTimeout: 300_000 });

/**
 * `ctx.db.field` in a mutation no device ran: its edits are authored by the component as one group
 * per field under the field epoch's hosted writer, in the mutation's transaction, and its verbs
 * return the identities that group names, as a device's do.
 */

const fields = {
  count: { table: "documents", rowId: "documents:job", field: "views" },
  text: { table: "documents", rowId: "documents:job", field: "title" },
} satisfies Record<string, Address>;

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    owner: v.string(),
    views: e.count(),
    tags: e.set(v.string()),
    title: e.text(),
  }),
});
const embedded = defineEmbedded({ component: jobComponent, schema });
const jobRow = branded("documents", "documents:job");
const row = { _id: "documents:job", _creationTime: 1, owner: "o", views: 0, tags: [], title: "" };

type Anchor =
  | { type: "start" | "end" }
  | { type: "before" | "after"; anchor: ScalarSelector<unknown> };

const tally = embedded.replicated.internalMutation({
  args: { fail: v.boolean() },
  handler: async (ctx, { fail }) => {
    await ctx.db.field("documents", jobRow, "views").add({ delta: 2n });
    const title = ctx.db.field("documents", jobRow, "title");
    const hello = await title.insert({ at: { type: "end" }, text: "hello" });
    await title.insert({
      at: { type: "after", anchor: { operationId: hello.id, scalarOffset: 4 } },
      text: "!",
    });
    if (fail) throw new Error("refused by the job");
    return { hello: hello.id };
  },
});

const write = embedded.replicated.internalMutation({
  args: { at: v.any(), text: v.string() },
  handler: async (ctx, args: { at: Anchor; text: string }) => ({
    id: (await ctx.db.field("documents", jobRow, "title").insert(args)).id,
  }),
});

const remove = embedded.replicated.internalMutation({
  args: { index: v.number() },
  handler: async (ctx, { index }) => {
    const title = ctx.db.field("documents", jobRow, "title");
    const located = await title.locate({ index });
    if (located === null) return { located };
    const { operationId, scalarOffset } = located.id;
    await title.retract({ scalars: [{ operationId, scalarOffset, count: 1 }] });
    return { located };
  },
});

const hide = embedded.replicated.internalMutation({
  args: { target: v.any(), visible: v.boolean() },
  handler: async (ctx, args: { target: GroupId<unknown>; visible: boolean }) => ({
    id: await ctx.db
      .field("documents", jobRow, "title")
      .group.visibility.assign({ targetGroupId: args.target, visible: args.visible }),
  }),
});

const reread = embedded.replicated.internalMutation({
  args: {},
  handler: async (ctx) => {
    const before = (await ctx.db.get(jobRow))?.title;
    const title = ctx.db.field("documents", jobRow, "title");
    await title.insert({ at: { type: "end" }, text: "ab" });
    const middle = (await ctx.db.get(jobRow))?.title;
    await title.insert({ at: { type: "end" }, text: "c" });
    await ctx.db.field("documents", jobRow, "views").add({ delta: 3n });
    const after = await ctx.db.get(jobRow);
    return { before, middle, after: after?.title, views: Number(after?.views) };
  },
});

const appendRead = embedded.replicated.internalMutation({
  args: { text: v.string() },
  handler: async (ctx, { text }) => {
    await ctx.db.field("documents", jobRow, "title").insert({ at: { type: "end" }, text });
    return (await ctx.db.get(jobRow))?.title;
  },
});

const locate = embedded.replicated.query({
  args: { index: v.number() },
  handler: async (ctx, { index }) =>
    await ctx.db.field("documents", jobRow, "title").locate({ index }),
});

/** The embedded component under convex-test, driven by the application's own functions. */
class Hosted {
  readonly host = new Host();

  async run<T>(registered: unknown, args: unknown): Promise<T> {
    // The registered function's declared return, which the test names at the call.
    return (await this.host.convex.run((ctx) =>
      fn.invoke(registered, new Job(ctx, [row]).context, args),
    )) as T;
  }

  async measure<T>(registered: unknown, args: unknown) {
    const measured = await this.host.measure((ctx) =>
      fn.invoke(registered, new Job(ctx, [row]).context, args),
    );
    // As `run`, the registered function's declared return.
    return { result: measured.result as T, cost: measured.cost };
  }

  async held(at: Address) {
    return await this.host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await this.host.fieldIdIn(ctx, at));
      if (field === null) throw new Error("field missing");
      const groups = await ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", 0),
        )
        .collect();
      return {
        value: (await new Fields(ctx).fold(field)).engine.materialize(field.kind),
        groups: groups.map((group) => group.groupId),
      };
    });
  }
}

/** The group an identity's operation belongs to, as its token names it. */
function groupOf(id: OperationId<unknown>): GroupId<unknown> {
  const named = Token.decode(id);
  if (named === undefined) throw new Error("not an identity token");
  return Token.group(named.scope, named.raw.subarray(0, 24));
}

describe("ctx.db.field in a mutation no device ran", () => {
  test("authors each field's edits as one group under its hosted writer", async () => {
    const hosted = new Hosted();
    await hosted.run(tally, { fail: false });
    await hosted.run(tally, { fail: false });
    const views = await hosted.held(fields.count);
    const title = await hosted.held(fields.text);
    expect(Number(views.value)).toBe(4);
    expect(title.value).toBe("hello!hello!");
    for (const [at, held] of [
      [fields.count, views],
      [fields.text, title],
    ] as const) {
      const writer = await hostedWriter(at, 0);
      expect(held.groups.every((id) => id.startsWith(writer))).toBe(true);
      expect(held.groups).toHaveLength(2);
    }
  });

  test("a job's reads see its own edits so far, as Convex reads a mutation's writes", async () => {
    const hosted = new Hosted();
    expect(await hosted.run(reread, {})).toEqual({
      before: "",
      middle: "ab",
      after: "abc",
      views: 3,
    });
    expect(await hosted.run(reread, {})).toEqual({
      before: "abc",
      middle: "abcab",
      after: "abcabc",
      views: 6,
    });
    expect((await hosted.held(fields.text)).value).toBe("abcabc");
  });

  test("a job that throws after its edits authors nothing", async () => {
    const hosted = new Hosted();
    await expect(hosted.run(tally, { fail: true })).rejects.toThrow("refused by the job");
    const held = await hosted.host.convex.run(
      async (ctx) => (await ctx.db.query("fields").collect()).length,
    );
    expect(held).toBe(0);
  });

  test("a verb returns the identity the committed group gives its operation, and a later mutation anchors on it", async () => {
    const hosted = new Hosted();
    const first = await hosted.run<{ hello: OperationId<unknown> }>(tally, { fail: false });
    const named = Token.decode(first.hello);
    const writer = await hostedWriter(fields.text, 0);
    expect(named?.kind).toBe("operation");
    expect(hex(named?.raw.subarray(0, 16) ?? new Uint8Array())).toBe(writer);
    const groups = (await hosted.held(fields.text)).groups;
    expect(groups).toEqual([`${writer}:0`]);
    expect(hex(named?.raw.subarray(16, 24) ?? new Uint8Array())).toBe("0".repeat(16));
    await hosted.run(write, { at: { type: "start" }, text: ">" });
    await hosted.run(write, {
      at: { type: "after", anchor: { operationId: first.hello, scalarOffset: 1 } },
      text: "_",
    });
    await hosted.run(write, {
      at: { type: "before", anchor: { operationId: first.hello, scalarOffset: 0 } },
      text: "[",
    });
    await hosted.run(write, { at: { type: "end" }, text: "]" });
    expect((await hosted.held(fields.text)).value).toBe(">[he_llo!]");
  });

  test("locate reads the scalar a text renders at an index, in a mutation and in a query, and a job deletes what it locates", async () => {
    const hosted = new Hosted();
    await hosted.run(write, { at: { type: "end" }, text: "abc" });
    const read = await hosted.run<LocatedScalar | null>(locate, { index: 1 });
    expect(read?.value).toBe("b");
    expect(await hosted.run(locate, { index: 3 })).toBeNull();
    const removed = await hosted.run<{ located: LocatedScalar | null }>(remove, { index: 1 });
    expect(removed.located?.value).toBe("b");
    expect(removed.located?.id.key).toBe(read?.id.key);
    expect((await hosted.held(fields.text)).value).toBe("ac");
    expect((await hosted.run<LocatedScalar | null>(locate, { index: 1 }))?.value).toBe("c");
    expect(await hosted.run(remove, { index: 2 })).toEqual({ located: null });
  });

  test("a job hides and shows an earlier group of the hosted writer with the visibility verb", async () => {
    const hosted = new Hosted();
    await hosted.run(write, { at: { type: "end" }, text: "ab" });
    const hidden = await hosted.run<{ id: OperationId<unknown> }>(write, {
      at: { type: "end" },
      text: "cd",
    });
    await hosted.run(hide, { target: groupOf(hidden.id), visible: false });
    expect((await hosted.held(fields.text)).value).toBe("ab");
    await hosted.run(hide, { target: groupOf(hidden.id), visible: true });
    expect((await hosted.held(fields.text)).value).toBe("abcd");
  });

  test("an edit naming what the deployment cannot author is refused unsupported, and lands nothing", async () => {
    const hosted = new Hosted();
    await hosted.run(write, { at: { type: "end" }, text: "a" });
    const refused = [
      embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => {
          const title = ctx.db.field("documents", jobRow, "title");
          const located = await title.locate({ index: 0 });
          if (located === null) throw new Error("nothing located");
          const { operationId, scalarOffset } = located.id;
          await title.mark.assign({
            scalars: [{ operationId, scalarOffset, count: 1 }],
            key: "bold",
            value: true,
            affinity: { start: "fixed", end: "fixed" },
          });
          return null;
        },
      }),
      embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => {
          const title = ctx.db.field("documents", jobRow, "title");
          const written = await title.insert({ at: { type: "start" }, text: "b" });
          await title.insert({
            at: { type: "before", anchor: { operationId: written.id, scalarOffset: 0 } },
            text: "c",
          });
          return null;
        },
      }),
    ];
    for (const job of refused) {
      await expect(hosted.run(job, {})).rejects.toMatchObject({
        data: { code: "EMBEDDED_UNSUPPORTED" },
      });
    }
    const held = await hosted.held(fields.text);
    expect(held.value).toBe("a");
    expect(held.groups).toHaveLength(1);
  });

  // Read cost laws: a mutation's read of a text it edited is the deployment's preview, the visible
  // text with the plan placed on it. With the edit that precedes it, it reads the projection along
  // the path to what renders, so ten times the hidden history adds at most a level on each path.
  test("a job's read of a text it edited previews the visible text, flat at 1x and 10x its history", async () => {
    await hegel.testAsync(async (tc) => {
      const visible = tc.draw(gs.integers({ minValue: 1, maxValue: 64 }));
      const text = tc.draw(gs.text({ alphabet: "xyz", minSize: 1, maxSize: 16 }));
      const previewed = async (history: number) => {
        const hosted = new Hosted();
        const typist = new Typist(fields.text);
        await grow(hosted.host, typist, history);
        for (let left = typist.length; left > visible; left = typist.length) {
          const step = await typist.splice(0, Math.min(left - visible, 1_024), "");
          expect((await hosted.host.push([step.effect])).result.outcome).toBe("applied");
          step.commit();
        }
        await hosted.host.folds();
        const read = await hosted.measure<string>(appendRead, { text });
        expect(read.result).toBe(`${"a".repeat(visible)}${text}`);
        return read.cost;
      };
      const small = await previewed(256);
      const large = await previewed(2_560);
      console.log(JSON.stringify({ visible, text, small, large }));
      const factor = Math.log(2_560) / Math.log(256);
      expect(large.queries).toBeLessThanOrEqual(Math.ceil(small.queries * factor));
      expect(large.documentsRead).toBeLessThanOrEqual(Math.ceil(small.documentsRead * factor));
      expect(large.bytesRead).toBeLessThanOrEqual(large.documentsRead * LEAF_BYTES);
    }, settings(3));
  });

  // Read cost laws: a locate and an anchored insertion read the text's projection along the path
  // to what they name and the unfolded tail. Ten times the text, in as many edits, adds at most a
  // page on each path; the pages read fill toward their byte bound as the text grows, so their
  // bytes stay within it.
  test("a query's locate and a job's before, after and end insertions read flat within a log factor at 1x and 10x text", async () => {
    const measured = async (length: number) => {
      const hosted = new Hosted();
      for (let at = 0; at < length; at += length / 64)
        await hosted.run(write, { at: { type: "end" }, text: "a".repeat(length / 64) });
      await hosted.host.folds();
      const middle = length / 2;
      const located = await hosted.measure<LocatedScalar | null>(locate, { index: middle });
      if (located.result === null) throw new Error("nothing located");
      const anchor = {
        operationId: located.result.id.operationId,
        scalarOffset: located.result.id.scalarOffset,
      };
      const before = await hosted.measure(write, { at: { type: "before", anchor }, text: "x" });
      const after = await hosted.measure(write, { at: { type: "after", anchor }, text: "y" });
      const end = await hosted.measure(write, { at: { type: "end" }, text: "z" });
      const text = "a".repeat(length);
      expect((await hosted.held(fields.text)).value).toBe(
        `${text.slice(0, middle)}xay${text.slice(middle + 1)}z`,
      );
      return { locate: located.cost, before: before.cost, after: after.cost, end: end.cost };
    };
    const small = await measured(16_384);
    const large = await measured(163_840);
    console.log(JSON.stringify({ small, large }));
    const factor = Math.log(163_840) / Math.log(16_384);
    for (const read of ["locate", "before", "after", "end"] as const) {
      expect(large[read].documentsRead).toBeLessThanOrEqual(
        Math.ceil(small[read].documentsRead * factor),
      );
      expect(large[read].bytesRead).toBeLessThanOrEqual(large[read].documentsRead * LEAF_BYTES);
    }
  });
});
