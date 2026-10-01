import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { TestCase } from "@hegeldev/hegel";
import type { JSONValue, ValidatorJSON } from "convex/values";
import { expect, test } from "vitest";

import { hashDocument, hashFields, hashValue } from "../../src/lib/hash";
import { Hosting } from "../../src/runtime/hosting";
import { ReadSet } from "../../src/runtime/push-envelope";
import type { IdMapping, StoredDoc, TableDef } from "../../src/storage/types";
import { FakeStore } from "../testkit/fake/store";
import { hostedIdNamed, localIdForIndex } from "../testkit/id";
import { settings } from "../testkit/merge/history";

/**
 * One id system on a device (AGENTS.md, "References"): a device row names every reference by its
 * local id, and a push's witnesses hash, bound and list what the device read as the deployment
 * holds it. Over drawn validators with `v.id` nested in objects, arrays, records and unions, a
 * point witness hashes exactly the deployment's row, and a range over a reference bounds by the
 * hosted id and hashes each member as the deployment does, once every id it names is mapped; an id
 * with no hosted mapping yet stays the device's.
 */

type Shape =
  | { kind: "id"; table: string }
  | { kind: "text" }
  | { kind: "object"; fields: Array<{ name: string; shape: Shape; optional: boolean }> }
  | { kind: "array"; item: Shape }
  | { kind: "record"; value: Shape }
  | { kind: "union"; members: Shape[] };

const TABLES = ["documents", "_storage"];

function shape(tc: TestCase, depth: number): Shape {
  if (depth === 0 || tc.draw(gs.booleans())) {
    return tc.draw(gs.booleans())
      ? { kind: "id", table: tc.draw(gs.sampledFrom(TABLES)) }
      : { kind: "text" };
  }
  switch (tc.draw(gs.integers({ minValue: 0, maxValue: 3 }))) {
    case 0:
      return {
        kind: "object",
        fields: Array.from(
          { length: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })) },
          (_, at) => ({
            name: `f${at}`,
            shape: shape(tc, depth - 1),
            optional: tc.draw(gs.booleans()),
          }),
        ),
      };
    case 1:
      return { kind: "array", item: shape(tc, depth - 1) };
    case 2:
      return { kind: "record", value: shape(tc, depth - 1) };
    default:
      return {
        kind: "union",
        members: [
          { kind: "id", table: "documents" },
          {
            kind: "object",
            fields: [{ name: "inner", shape: shape(tc, depth - 1), optional: false }],
          },
        ],
      };
  }
}

function validator(of: Shape): ValidatorJSON {
  switch (of.kind) {
    case "id":
      return { type: "id", tableName: of.table };
    case "text":
      return { type: "string" };
    case "object":
      return {
        type: "object",
        value: Object.fromEntries(
          of.fields.map(({ name, shape: child, optional }) => [
            name,
            { fieldType: validator(child), optional },
          ]),
        ),
      };
    case "array":
      return { type: "array", value: validator(of.item) };
    case "record":
      return {
        type: "record",
        keys: { type: "string" },
        values: { fieldType: validator(of.value), optional: false as const },
      };
    case "union":
      return { type: "union", value: of.members.map(validator) };
  }
}

/** A row's references: each drawn row of `table` by its index, held under a local and a hosted id. */
type Reference = { table: string; index: number };

/** The value as the deployment and as the device hold it, from the drawn references. */
function value(
  tc: TestCase,
  of: Shape,
  name: (reference: Reference, side: "hosted" | "local") => string,
): { hosted: JSONValue; local: JSONValue } {
  switch (of.kind) {
    case "id": {
      const reference = {
        table: of.table,
        index: tc.draw(gs.integers({ minValue: 1, maxValue: 4 })),
      };
      return { hosted: name(reference, "hosted"), local: name(reference, "local") };
    }
    case "text": {
      // A string no validator types as an id is the same on both sides, however it looks.
      const text = localIdForIndex("documents", tc.draw(gs.integers({ minValue: 1, maxValue: 4 })));
      return { hosted: text, local: text };
    }
    case "object": {
      const hosted: Record<string, JSONValue> = {};
      const local: Record<string, JSONValue> = {};
      for (const field of of.fields) {
        if (field.optional && tc.draw(gs.booleans())) continue;
        const child = value(tc, field.shape, name);
        hosted[field.name] = child.hosted;
        local[field.name] = child.local;
      }
      return { hosted, local };
    }
    case "array":
    case "record": {
      const children = Array.from(
        { length: tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) },
        () => value(tc, of.kind === "array" ? of.item : of.value, name),
      );
      if (of.kind === "array") {
        return {
          hosted: children.map((child) => child.hosted),
          local: children.map((child) => child.local),
        };
      }
      return {
        hosted: Object.fromEntries(children.map((child, at) => [`k${at}`, child.hosted])),
        local: Object.fromEntries(children.map((child, at) => [`k${at}`, child.local])),
      };
    }
    case "union":
      return value(tc, tc.draw(gs.sampledFrom(of.members)), name);
  }
}

test("a push's witnesses read as the deployment holds what the device read", async () => {
  await hegel.testAsync(async (tc) => {
    const nested = shape(tc, 3);
    const schema = new Map<string, TableDef>([
      [
        "items",
        {
          name: "items",
          placement: "replicated",
          columns: [{ name: "ref" }],
          indexes: [{ name: "by_ref", fields: ["ref"] }],
          document: {
            type: "object",
            value: {
              ref: { fieldType: { type: "id", tableName: "documents" }, optional: false },
              nested: { fieldType: validator(nested), optional: false },
            },
          },
        },
      ],
    ]);
    // Each referenced row has a local id; a drawn subset has its hosted id too.
    const mapped = new Map<string, string>();
    const decided = new Set<string>();
    const name = ({ table, index }: Reference, side: "hosted" | "local"): string => {
      const local = localIdForIndex(table, index);
      const key = `${table}\0${local}`;
      if (!decided.has(key)) {
        decided.add(key);
        if (tc.draw(gs.booleans())) {
          mapped.set(key, hostedIdNamed(`${table === "_storage" ? "s" : "d"}${index}`));
        }
      }
      return side === "local" ? local : (mapped.get(key) ?? local);
    };
    const store = new FakeStore({
      id: {
        read: async (table: string, localId: string): Promise<IdMapping | undefined> => {
          const convexId = mapped.get(`${table}\0${localId}`);
          return convexId === undefined
            ? undefined
            : { table, localId, mapping: "mapped", convexId, createdTime: 1, updatedTime: 1 };
        },
      },
    });
    const reads = new ReadSet(new Hosting(store, schema));
    const rows = Array.from(
      { length: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })) },
      (_, at) => {
        const reference: Reference = { table: "documents", index: 1 };
        const ref = { hosted: name(reference, "hosted"), local: name(reference, "local") };
        const drawn = value(tc, nested, name);
        const id = localIdForIndex("items", at + 1);
        const device: StoredDoc = {
          _id: id,
          _creationTime: 1,
          ref: ref.local,
          nested: drawn.local,
        };
        const deployment = {
          _id: `hosted-${at}`,
          _creationTime: 1,
          ref: ref.hosted,
          nested: drawn.hosted,
        };
        return { device, deployment, ref };
      },
    );
    const [first] = rows;
    if (first === undefined) return;
    const fields: Set<string> | "row" = tc.draw(gs.booleans()) ? new Set(["nested"]) : "row";
    reads.point({
      table: "items",
      id: first.device._id,
      version: 1,
      row: first.device,
      omitted: [],
      fields,
      merge: [],
    });
    reads.range({
      table: "items",
      index: "by_ref",
      equality: [{ field: "ref", value: first.ref.local }],
      order: "asc",
      members: rows.map(({ device }) => device),
      omitted: [],
      version: 1,
    });
    const [point, range] = await reads.witnesses();
    const read = fields === "row" ? undefined : [...fields];
    expect(point).toMatchObject({
      kind: "point",
      rowId: first.device._id,
      plainHash: await hashFields(first.deployment, read),
    });
    const memberHashes = await Promise.all(rows.map(({ deployment }) => hashDocument(deployment)));
    expect(range).toEqual({
      kind: "range",
      table: "items",
      index: "by_ref",
      equality: [{ field: "ref", value: first.ref.hosted }],
      order: "asc",
      members: rows.map(({ device }) => device._id),
      memberHashes,
      membersHash: await hashValue(
        rows.map(({ device }, at) => ({ id: device._id, hash: memberHashes[at] })),
      ),
    });
  }, settings(200));
});
