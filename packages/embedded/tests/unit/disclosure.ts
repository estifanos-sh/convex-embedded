import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { Reader, tables } from "../../src/runtime/database";
import { Disclosure } from "../../src/schema/disclosure";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import type { StoredDoc } from "../../src/storage/types";
import { component as componentApi, protocol } from "../testkit/component";
import { localIdForKey } from "../testkit/id";
import { FakeStore } from "../testkit/fake/store";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";
import { at, forged, rows as listed, text } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), title: e.text(), body: e.text() }),
});
const runtime = tables(schema.runtime);
const installation = "components/embedded/protocol:pull";
const component = componentApi({
  protocol: {
    pull: protocol("pull"),
    causalRead: protocol("causalRead"),
    materialize: protocol("materialize"),
  },
});

type Row = { owner: string; title: string; body: string };
type Field = "title" | "body";
/**
 * One thing a handler does with one row: read a plain or collaborative field, test whether the
 * row holds the body, read the body only when the title is long, or copy the whole row.
 */
type Step = { row: number; access: "owner" | Field | "has" | "branch" | "spread" };
type Document = { owner: string; title: string; body: string };

const scalar = gs.sampledFrom<string>(["a", "b", " ", "é"]);
const words = gs.arrays(scalar, { maxSize: 6 }).map((scalars: string[]) => scalars.join(""));

/** A handler that walks `plan` over the rows `all` reads. */
function handler(plan: readonly Step[]) {
  return async (all: () => Promise<readonly Document[]>): Promise<unknown[]> => {
    const rows = await all();
    const out: unknown[] = [];
    for (const { row, access } of plan) {
      const document = rows[row % rows.length];
      if (document === undefined) continue;
      if (access === "owner" || access === "title" || access === "body") out.push(document[access]);
      else if (access === "has") out.push("body" in document ? "held" : "absent");
      else if (access === "branch") out.push(document.title.length > 2 ? document.body : null);
      else {
        const { title, body, owner } = { ...document };
        out.push([owner, title, body]);
      }
    }
    return out;
  };
}

/** The collaborative fields `plan` reads of `rows`, worked out from the plan alone. */
function expected(plan: readonly Step[], rows: readonly Row[]): Field[] {
  const read = new Set<Field>();
  for (const { row, access } of plan) {
    const document = rows[row % rows.length];
    if (document === undefined) continue;
    if (access === "title" || access === "body") read.add(access);
    if (access === "has") read.add("body");
    if (access === "spread") {
      read.add("title");
      read.add("body");
    }
    if (access === "branch") {
      read.add("title");
      if (document.title.length > 2) read.add("body");
    }
  }
  return [...read].sort();
}

/** The deployment's run: the replicated query, its rows materialized by the component. */
async function deployment(plan: readonly Step[], rows: readonly Row[]) {
  const held = rows.map((row, index) => ({
    _id: `documents:${index}`,
    _creationTime: index,
    ...row,
  }));
  const run = handler(plan);
  const embedded = defineEmbedded({ component, schema });
  const query = embedded.replicated.query({
    args: {},
    returns: v.any(),
    handler: async (ctx) => await run(() => ctx.db.query("documents").collect()),
  });
  const built = new Set<string>();
  const result = await fn.invoke(
    query,
    {
      db: { query: () => ({ collect: async () => held }), normalizeId: () => null },
      meta: { getFunctionMetadata: async () => ({ name: "documents:run", visibility: "public" }) },
      runQuery: async (_reference: unknown, args: unknown) =>
        listed(at(args, "rows")).map((row) => {
          const rowId = text(at(row, "rowId"));
          const document = held.find(({ _id }) => _id === rowId);
          const values: Record<string, unknown> = {};
          for (const field of listed(at(row, "fields")).map(text)) {
            built.add(field);
            values[field] = field === "title" ? document?.title : document?.body;
          }
          return { table: "documents", rowId, values };
        }),
    },
    { embeddedTransport: { installation, stack: [] } },
  );
  const disclosed = new Set<string>();
  for (const row of listed(at(result, "rows"))) {
    const fields = at(row, "disclosedFields") ?? at(row, "mergeFields");
    for (const field of listed(fields).map(text)) disclosed.add(field);
  }
  return { result: at(result, "result"), disclosed: [...disclosed].sort(), built };
}

/** The device's run: the same handler over its store, which builds only the fields it is asked. */
async function device(plan: readonly Step[], rows: readonly Row[]) {
  const held: StoredDoc[] = rows.map((row, index) => ({
    _id: localIdForKey("documents", `d${index}`),
    _creationTime: index,
    ...row,
  }));
  const built = new Set<string>();
  const shaped = (document: StoredDoc, merge: readonly string[] | undefined): StoredDoc => {
    const { title, body, ...plain } = document;
    const fields = merge ?? ["title", "body"];
    for (const field of fields) built.add(field);
    return {
      ...plain,
      ...(fields.includes("title") ? { title } : {}),
      ...(fields.includes("body") ? { body } : {}),
    };
  };
  const store = new FakeStore({
    doc: {
      read: async () => undefined,
      version: { read: async () => 1 },
      page: {
        read: async (spec) => ({
          docs: held.map((document) => shaped(document, spec.merge)),
          cursor: null,
        }),
      },
    },
    merge: { manifest: { read: async () => undefined } },
  });
  const run = handler(plan);
  const { value, disclosure } = await Disclosure.run(async (disclosure) => {
    const db = new Reader(store, runtime, undefined, "replicated", disclosure);
    return await run(async () => forged(await db.query("documents").collect()));
  });
  return { result: value, disclosed: disclosure.disclosed("documents"), built };
}

test("the device and the deployment disclose the same fields: exactly those the handler reads", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(
      gs.arrays(
        gs.tuples(words, words, words).map(([owner, title, body]: [string, string, string]) => ({
          owner,
          title,
          body,
        })),
        { minSize: 1, maxSize: 4 },
      ),
    );
    const plan = tc.draw(
      gs.arrays(
        gs
          .tuples(
            gs.integers({ minValue: 0, maxValue: 3 }),
            gs.sampledFrom<Step["access"]>(["owner", "title", "body", "has", "branch", "spread"]),
          )
          .map(([row, access]: [number, Step["access"]]): Step => ({ row, access })),
        { maxSize: 6 },
      ),
    );
    const hosted = await deployment(plan, rows);
    const local = await device(plan, rows);
    const read: string[] = expected(plan, rows);
    expect(local.result).toEqual(hosted.result);
    expect(local.disclosed).toEqual(hosted.disclosed);
    expect(local.disclosed).toEqual(read);
    // A field the handler never reads is never built, on either side.
    expect([...hosted.built].filter((field) => !read.includes(field))).toEqual([]);
    expect([...local.built].filter((field) => !read.includes(field))).toEqual([]);
  }, settings(200));
});
