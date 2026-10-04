import { v } from "convex/values";
import { beforeEach, describe, expect, test } from "vitest";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { api } from "../../src/component/_generated/api";
import { convexOf, drawConvex } from "../testkit/convex";
import { Job, jobComponent } from "../testkit/job";
import { documentShape } from "../../src/schema/shape";
import { frame, OTHER } from "../testkit/merge/group";
import { bytesHash } from "../../src/lib/hash";
import { hex } from "../../src/merge/identity";
import { canonicalMarks, drawRich, type Rich } from "../testkit/rich";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";

const schema = defineEmbeddedSchema({
  counters: replicatedTable({ owner: v.string(), value: e.count(), members: e.set(v.string()) }),
});

const row = { _id: "counters:1", _creationTime: 1, owner: "o", value: 0, members: [] };
const counter = branded("counters", row._id);

describe("ctx.db.patch of a collaborative field from application server code", () => {
  const embedded = defineEmbedded({ component: jobComponent, schema });
  // A fresh deployment per test: the hosted writer's counter is the field's, so a sibling's edits
  // would move every counter this file asserts on.
  let hosted: Host;
  beforeEach(() => {
    hosted = new Host();
  });
  const run = (registered: unknown, args: unknown, job?: (ctx: Job) => void) =>
    hosted.convex.run(async (ctx) => {
      const context = new Job(ctx, [row]);
      job?.(context);
      return await fn.invoke(registered, context.context, args);
    });

  test("an internal job patches a count as the field's hosted writer, each run reading the last", async () => {
    await hegel.testAsync(async (tc) => {
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: -5, maxValue: 5 }), { minSize: 1, maxSize: 4 }),
      );
      const host = new Host();
      const tally = embedded.replicated.internalMutation({
        args: { delta: v.number() },
        handler: async (ctx, args) => {
          const read = await ctx.db.get(counter);
          if (read === null) throw new Error("missing");
          await ctx.db.patch(counter, { value: read.value + args.delta });
          return read.value;
        },
      });
      let expected = 0;
      for (const delta of deltas) {
        const read = await host.convex.run(async (ctx) =>
          fn.invoke(tally, new Job(ctx, [row]).context, { delta }),
        );
        expect(read).toBe(expected);
        expected += delta;
      }
      const settled = await host.convex.run(async (ctx) =>
        fn.invoke(tally, new Job(ctx, [row]).context, { delta: 0 }),
      );
      expect(settled).toBe(expected);
    }, settings(10));
  });

  test("a job's edit dirties the pages that hold its row, by id alone", async () => {
    const tally = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.patch(counter, { value: 1 });
        return null;
      },
    });
    let changed: unknown[] = [];
    await run(tally, {}, (job) => {
      changed = job.changed;
    });
    expect(changed).toEqual([{ rows: [{ table: "counters", id: row._id, keys: [] }] }]);
  });

  test("a job patching a missing row is refused before the component", async () => {
    const tally = embedded.replicated.internalMutation({
      args: { id: v.string() },
      handler: async (ctx, args) => {
        await ctx.db.patch(branded("counters", args.id), { value: 1 });
        return null;
      },
    });
    await expect(run(tally, { id: "counters:404" })).rejects.toBeDefined();
  });
});

const notes = defineEmbeddedSchema({
  notes: replicatedTable({
    owner: v.string(),
    value: e.count(),
    tags: e.set(v.string()),
    body: e.text(),
  }),
  pages: replicatedTable({
    owner: v.string(),
    outline: e.doc(
      v.object({
        title: v.optional(e.text()),
        tags: v.optional(e.set(v.string())),
        votes: v.optional(e.count()),
        items: v.optional(e.list(v.object({ label: v.string() }))),
        note: v.optional(v.any()),
      }),
    ),
  }),
});

describe("ctx.db.insert of a row with collaborative fields from application server code", () => {
  const embedded = defineEmbedded({ component: jobComponent, schema: notes });
  const fields = ["value", "tags", "body"];
  const read = (host: Host, rowId: string) =>
    host.convex.run(async (ctx) => {
      const [row] = await ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: "notes", rowId, fields }],
      });
      // A field nothing authored holds no state and reads as its kind's empty value.
      const values = { value: 0, tags: [], body: "", ...(row?.values as Record<string, unknown>) };
      // A set reads in canonical member order; the law is about its members.
      return { ...values, tags: [...(values.tags as string[])].sort() };
    });

  test("a job seeds each field of the row it inserts as the field epoch's hosted writer, in its own transaction, and a later job's patch builds on the seed", async () => {
    await hegel.testAsync(async (tc) => {
      const word = gs.text({ alphabet: "abc ", maxSize: 6 });
      const value = tc.draw(gs.integers({ minValue: -5, maxValue: 5 }));
      const tags = [...new Set(tc.draw(gs.arrays(word, { maxSize: 3 })))].sort();
      const body = tc.draw(word);
      const rewritten = tc.draw(gs.optional(word)) ?? undefined;
      const appended = tc.draw(word);
      const host = new Host();
      const create = embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => {
          const id = await ctx.db.insert("notes", { owner: "o", value, tags, body });
          if (rewritten !== undefined) await ctx.db.patch(id, { body: rewritten });
          return id;
        },
      });
      const jobs: Job[] = [];
      const id = await host.convex.run(async (ctx) => {
        const job = new Job(ctx, []);
        jobs.push(job);
        return (await fn.invoke(create, job.context, {})) as string;
      });
      const seeded = rewritten ?? body;
      expect(await read(host, id)).toEqual({ value, tags, body: seeded });

      const [row] = jobs[0]?.inserted ?? [];
      if (row === undefined) throw new Error("the job inserted no row");
      const append = embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => {
          const current = await ctx.db.get(branded("notes", id));
          if (current === null) throw new Error("missing");
          await ctx.db.patch(branded("notes", id), { body: `${current.body}${appended}` });
          return null;
        },
      });
      await host.convex.run(async (ctx) => fn.invoke(append, new Job(ctx, [row]).context, {}));
      expect(await read(host, id)).toEqual({ value, tags, body: `${seeded}${appended}` });
    }, settings(10));
  });

  test("a job inserts a document holding every nested kind and any Convex value, seeded whole as its hosted writer", async () => {
    await hegel.testAsync(async (tc) => {
      const word = gs.text({ alphabet: "abc ", maxSize: 6 });
      const outline: Record<string, unknown> = {};
      if (tc.draw(gs.booleans())) outline.title = tc.draw(word);
      if (tc.draw(gs.booleans()))
        outline.tags = [...new Set(tc.draw(gs.arrays(word, { maxSize: 3 })))].sort();
      if (tc.draw(gs.booleans()))
        outline.votes = tc.draw(gs.integers({ minValue: -5, maxValue: 5 }));
      if (tc.draw(gs.booleans()))
        outline.items = tc.draw(gs.arrays(word, { maxSize: 3 })).map((label) => ({ label }));
      if (tc.draw(gs.booleans())) outline.note = drawConvex(tc, 2);
      const host = new Host();
      const create = embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => await ctx.db.insert("pages", { owner: "o", outline } as never),
      });
      const id = await host.convex.run(
        async (ctx) => (await fn.invoke(create, new Job(ctx, []).context, {})) as string,
      );
      const shape = documentShape(
        notes.analysis.storeSchema.tables.find(({ name }) => name === "pages") ?? {},
        "outline",
      );
      const held = await host.convex.run(async (ctx) => {
        const [row] = await ctx.runQuery(api.protocol.materialize, {
          rows: [{ table: "pages", rowId: id, fields: ["outline"], shapes: { outline: shape } }],
        });
        return (row?.values as { outline?: Record<string, unknown> } | undefined)?.outline ?? {};
      });
      const meant = (value: Record<string, unknown>) => ({
        ...value,
        ...(Array.isArray(value.tags) ? { tags: [...(value.tags as string[])].sort() } : {}),
        ...(Array.isArray(value.items)
          ? {
              items: (value.items as Record<string, unknown>[]).map(
                ({ _id: _ignored, ...item }) => item,
              ),
            }
          : {}),
      });
      expect(convexOf(meant(held))).toBe(convexOf(meant(outline)));
    }, settings(20));
  });

  test("a job that throws after inserting a row with collaborative fields authors nothing", async () => {
    const host = new Host();
    const failing = embedded.replicated.internalMutation({
      args: {},
      handler: async (ctx) => {
        await ctx.db.insert("notes", { owner: "o", value: 1, tags: ["a"], body: "seed" });
        throw new Error("refused");
      },
    });
    await expect(
      host.convex.run(async (ctx) => fn.invoke(failing, new Job(ctx, []).context, {})),
    ).rejects.toThrow("refused");
    expect(await read(host, "notes:new0")).toEqual({ value: 0, tags: [], body: "" });
  });
});

const posts = defineEmbeddedSchema({
  posts: replicatedTable({
    owner: v.string(),
    content: e.text({ marks: true }),
    extra: v.optional(e.text({ marks: true })),
  }),
});

describe("a rich text written from application server code", () => {
  const embedded = defineEmbedded({ component: jobComponent, schema: posts });
  const RICH = { kind: "text", marks: true } as const;
  const read = (host: Host, rowId: string, field: "content" | "extra") =>
    host.convex.run(async (ctx) => {
      const [row] = await ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: "posts", rowId, fields: [field], shapes: { [field]: RICH } }],
      });
      const value = (row?.values as Record<string, Rich | undefined> | undefined)?.[field];
      return canonicalMarks(value ?? { text: "", marks: [] });
    });

  test("a job inserts and patches a rich text, marks included, and each write reads back as written", async () => {
    await hegel.testAsync(async (tc) => {
      const seeded = drawRich(tc, undefined);
      const host = new Host();
      const rows: Array<{ _id: string } & Record<string, unknown>> = [];
      const create = embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => await ctx.db.insert("posts", { owner: "o", content: seeded }),
      });
      const id = await host.convex.run(async (ctx) => {
        const job = new Job(ctx, []);
        const inserted = (await fn.invoke(create, job.context, {})) as string;
        rows.push(...job.inserted);
        return inserted;
      });
      expect(await read(host, id, "content")).toEqual(seeded);
      let held = seeded;
      for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 3 })); step > 0; step -= 1) {
        const field = tc.draw(gs.sampledFrom(["content", "extra"] as const));
        const next = drawRich(tc, field === "content" ? held : await read(host, id, "extra"));
        const write = embedded.replicated.internalMutation({
          args: {},
          handler: async (ctx) => {
            await ctx.db.patch(branded("posts", id), { [field]: next });
            return null;
          },
        });
        await host.convex.run(async (ctx) => fn.invoke(write, new Job(ctx, rows).context, {}));
        expect(await read(host, id, field)).toEqual(next);
        if (field === "content") held = next;
      }

      // A device that saw none of it inserts at the start concurrently: the deployment keeps both,
      // the job's characters and marks around the device's, and a job's next patch builds on that.
      const payload = frame(
        OTHER,
        0n,
        [],
        [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("Z") }],
      ).bytes.slice().buffer;
      const hash = await bytesHash(payload);
      await host.push([
        {
          effectId: "device:0",
          actorId: hex(OTHER),
          table: "posts",
          rowId: id,
          field: "content",
          kind: "text",
          payload,
          hash,
          intent: { op: "merge", updateHash: hash },
        },
      ]);
      const merged = await read(host, id, "content");
      const at = Array.from(merged.text).indexOf("Z");
      expect(at).toBeGreaterThanOrEqual(0);
      expect(Array.from(merged.text).toSpliced(at, 1).join("")).toBe(held.text);
      const unshifted = canonicalMarks({
        text: held.text,
        marks: merged.marks.flatMap((mark) => {
          const from = mark.from > at ? mark.from - 1 : mark.from;
          const to = mark.to > at ? mark.to - 1 : mark.to;
          return from < to ? [{ ...mark, from, to }] : [];
        }),
      });
      expect(unshifted).toEqual(held);
      const after = drawRich(tc, merged);
      const patch = embedded.replicated.internalMutation({
        args: {},
        handler: async (ctx) => {
          await ctx.db.patch(branded("posts", id), { content: after });
          return null;
        },
      });
      await host.convex.run(async (ctx) => fn.invoke(patch, new Job(ctx, rows).context, {}));
      expect(await read(host, id, "content")).toEqual(after);
    }, settings(20));
  });
});
