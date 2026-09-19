import { expect, test } from "vitest";

import {
  guardDisclosure,
  normalizeDisclosure,
  omitHiddenFields,
  type DisclosureMap,
} from "../../src/schema/disclosure";
import type { QueryMergeDisclosure } from "../../src/server/query";

const validDeclaration: QueryMergeDisclosure = {
  documents: ["title"],
} satisfies DisclosureMap;
// @ts-expect-error disclosure fields must be readonly arrays of strings
const invalidDeclaration: QueryMergeDisclosure = { documents: [1] };
void validDeclaration;
void invalidDeclaration;

const fields: ReadonlyMap<string, ReadonlyMap<string, unknown>> = new Map([
  [
    "documents",
    new Map([
      ["title", "text"],
      ["body.heading", "text"],
      ["body.style", "map"],
    ]),
  ],
  ["users", new Map([["name", "text"]])],
]);

test("normalizes disclosure as a closed-world, sorted field list", () => {
  expect(
    normalizeDisclosure(
      { users: ["name"], documents: ["body.style", "body.heading", "body.heading"] },
      fields,
    ),
  ).toEqual({ documents: ["body.heading", "body.style"], users: ["name"] });
  expect(normalizeDisclosure({ users: [] }, fields)).toEqual({ users: [] });
  expect(() => normalizeDisclosure({ documents: ["body.missing"] }, fields)).toThrow(
    "Unknown merge field",
  );
  expect(() => normalizeDisclosure({ comments: [] }, fields)).toThrow("Unknown replicated table");
});

test("guards nested merge paths while preserving plain siblings", () => {
  const document = guardDisclosure(
    "documents",
    {
      title: "hello",
      body: { heading: "Heading", style: "bold", caption: "plain" },
      plain: "kept",
    },
    ["title", "body.heading", "body.style"],
    ["body.heading"],
  );

  expect(() => document.title).toThrow("documents.title");
  const body = document.body as Record<string, unknown>;
  expect(body).toEqual({ heading: "Heading", caption: "plain" });
  expect(body.heading).toBe("Heading");
  expect(body.caption).toBe("plain");
  expect(() => body.style).toThrow("documents.body.style");
  expect(() => "style" in body).toThrow("documents.body.style");
  expect(Object.keys(body)).toEqual(["heading", "caption"]);
  expect(JSON.stringify(body)).toBe('{"heading":"Heading","caption":"plain"}');
  expect(() => document.title).toThrow("documents.title");
});

test("drops only undisclosed merge names from a row overlay", () => {
  expect(
    omitHiddenFields({ title: "hello", body: "large", other: 1 }, ["body", "title"], ["title"]),
  ).toEqual({ other: 1, title: "hello" });
  expect(omitHiddenFields({ expanded: true }, [], [])).toEqual({ expanded: true });
  expect(omitHiddenFields({ title: "hello" }, ["title"], ["title"])).toEqual({ title: "hello" });
  expect(omitHiddenFields({ body: { heading: "large" } }, ["body"], ["body.heading"])).toEqual({
    body: { heading: "large" },
  });
  expect(omitHiddenFields(undefined, ["title"], [])).toBeUndefined();
});
