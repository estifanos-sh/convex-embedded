import { v } from "convex/values";
import { expect, test } from "vitest";

import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, protocol } from "../testkit/component";
import { branded } from "../testkit/id";
import * as fn from "../testkit/registered";
import { at, rows as listed } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), title: e.text(), body: e.text() }),
});
const installation = "components/embedded/protocol:causalRead";
const component = componentApi({
  protocol: {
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
 * One captured run of `query` over `rows`, and its work: every collaborative field value a
 * captured row carries, which the run built from the copy its row keeps, and the scalars those
 * values hold. A run reads no component.
 */
async function run(query: unknown, rows: Document[]) {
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
      runQuery: async () => {
        throw new Error("A page reads nothing past its rows.");
      },
    },
    { embeddedTransport: { installation, stack: [] } },
  );
  const captured = listed(at(result, "rows"));
  const work = { fields: [] as string[], scalars: 0 };
  for (const row of captured) {
    for (const field of ["title", "body"]) {
      const value = at(row, "fields", field);
      if (typeof value !== "string") continue;
      work.fields.push(field);
      work.scalars += value.length;
    }
  }
  return { result: at(result, "result"), rows: captured, work };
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

test("an optional collaborative field no write set reads as absent, a required one as empty", async () => {
  const optional = defineEmbeddedSchema({
    notes: replicatedTable({ owner: v.string(), note: v.optional(e.text()), body: e.text() }),
  });
  const embedded = defineEmbedded({ component, schema: optional });
  const whole = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) => await ctx.db.get("notes", branded("notes", "notes:0")),
  });
  const row = { _id: "notes:0", _creationTime: 0, owner: "o" };
  const result = await fn.invoke(
    whole,
    {
      db: {
        get: async () => row,
        query: () => ({ collect: async () => [row], take: async () => [row] }),
        normalizeId: () => null,
      },
      meta: {
        getFunctionMetadata: async () => ({ name: "notes:get", visibility: "public" }),
      },
      runQuery: async () => {
        throw new Error("A read reads nothing past its row.");
      },
    },
    { embeddedTransport: { installation, stack: [] } },
  );
  const answered = at(result, "result");
  expect(answered).toMatchObject({ owner: "o", body: "" });
  expect(answered).not.toHaveProperty("note");
});
