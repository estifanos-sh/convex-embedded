import { v } from "convex/values";
import { expect, test } from "vitest";

import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, protocol } from "../testkit/component";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";
import { at, rows as listed, text } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), title: e.text(), body: e.text() }),
});
const installation = "components/embedded/protocol:pull";
const component = componentApi({
  protocol: {
    pull: protocol("pull"),
    causalRead: protocol("causalRead"),
    materialize: protocol("materialize"),
  },
});

type Document = { _id: string; _creationTime: number; owner: string; title: string; body: string };

function documents(count: number, bodyScalars: number): Document[] {
  return Array.from({ length: count }, (_unused, index) => ({
    _id: `documents:${index}`,
    _creationTime: index,
    owner: "o",
    title: `T${index}`,
    body: "b".repeat(bodyScalars),
  }));
}

/**
 * One captured run of `query` over `rows`, counting the component's work: every field value it
 * materialized and the scalars those values hold.
 */
async function run(query: unknown, rows: Document[]) {
  const work = { fields: [] as string[], scalars: 0 };
  const result = await fn.invoke(
    query,
    {
      db: {
        get: async (_table: string, id: string) => rows.find((row) => row._id === id) ?? null,
        query: () => ({
          collect: async () => rows,
          take: async (n: number) => rows.slice(0, n),
        }),
        normalizeId: () => null,
      },
      meta: {
        getFunctionMetadata: async () => ({ name: "documents:page", visibility: "public" }),
      },
      runQuery: async (reference: unknown, args: unknown) => {
        if (reference !== component.protocol.materialize) throw new Error("Unexpected query.");
        return listed(at(args, "rows")).map((row) => {
          const rowId = text(at(row, "rowId"));
          const held = rows.find((document) => document._id === rowId);
          const values: Record<string, unknown> = {};
          for (const field of listed(at(row, "fields")).map(text)) {
            const value = held?.[field === "title" ? "title" : "body"] ?? "";
            work.fields.push(field);
            work.scalars += value.length;
            values[field] = value;
          }
          return { table: "documents", rowId, values };
        });
      },
    },
    { embeddedTransport: { installation, stack: [] } },
  );
  return { result: at(result, "result"), rows: listed(at(result, "rows")), work };
}

test("a query that never reads a collaborative field builds none and discloses none", async () => {
  const embedded = defineEmbedded({ component, schema });
  const owners = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) =>
      (await ctx.db.query("documents").collect()).map((document) => document.owner),
  });
  const { result, rows, work } = await run(owners, documents(4, 32));
  expect(result).toEqual(["o", "o", "o", "o"]);
  expect(work.fields).toEqual([]);
  for (const row of rows) expect(at(row, "disclosedFields")).toEqual([]);
});

test("a read of one collaborative field builds that field alone", async () => {
  const embedded = defineEmbedded({ component, schema });
  const titles = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) =>
      (await ctx.db.query("documents").collect()).map((document) => document.title),
  });
  const { result, rows, work } = await run(titles, documents(3, 32));
  expect(result).toEqual(["T0", "T1", "T2"]);
  expect(new Set(work.fields)).toEqual(new Set(["title"]));
  for (const row of rows) {
    expect(at(row, "disclosedFields")).toEqual(["title"]);
    expect(at(row, "fields", "body")).toBeUndefined();
  }
});

test("a returned row discloses and builds every collaborative field it carries", async () => {
  const embedded = defineEmbedded({ component, schema });
  const whole = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) => await ctx.db.get("documents", branded("documents", "documents:0")),
  });
  const { result, rows, work } = await run(whole, documents(1, 3));
  expect(result).toMatchObject({ title: "T0", body: "bbb" });
  expect(new Set(work.fields)).toEqual(new Set(["title", "body"]));
  expect(rows[0]).not.toHaveProperty("disclosedFields");
});

test("a field read only on some branch is built once the branch reads it", async () => {
  const embedded = defineEmbedded({ component, schema });
  const bodies = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) =>
      (await ctx.db.query("documents").collect()).map((document) =>
        document.title === "T1" ? document.body : document.owner,
      ),
  });
  const { result, rows } = await run(bodies, documents(3, 2));
  expect(result).toEqual(["o", "bb", "o"]);
  for (const row of rows) expect(row).not.toHaveProperty("disclosedFields");
});

test("a list page's work does not grow with the bodies it never reads", async () => {
  const embedded = defineEmbedded({ component, schema });
  const titles = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) =>
      (await ctx.db.query("documents").take(16)).map((document) => document.title),
  });
  const small = await run(titles, documents(16, 64));
  const large = await run(titles, documents(16, 640));
  expect(large.result).toEqual(small.result);
  expect(large.work).toEqual(small.work);
  expect(small.work.fields).toEqual(Array.from({ length: 16 }, () => "title"));
});
