import {
  analyzeEmbeddedSchema,
  Bundle,
  Project,
  type EmbeddedSchemaAnalysis,
} from "@estifanos-sh/convex-embedded/bundler";
import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ title: v.string() }),
});

function generate(analysis: EmbeddedSchemaAnalysis) {
  return Bundle.open(new Project({ analysis }));
}
void generate;

describe("published bundler API", () => {
  test("exposes the schema analysis required by its generators", () => {
    expect(analyzeEmbeddedSchema(schema).tables).toEqual(["notes"]);
  });
});
