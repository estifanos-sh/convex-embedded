import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { validate } from "../../../src/kernel/validate.js";

/**
 * Drives the production validator against the shared semantic-invalid corpus.
 *
 * Each case delivers a set of already-accepted groups and then one attempt that must be refused
 * with an exact code. The accepted groups are included in the validated scenario, because most of
 * these faults are only visible in relation to the history the attempt claims to follow.
 */
const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

type Case = {
  name: string;
  epoch: string;
  containers: { id: string; kind: string }[];
  accepted: unknown[];
  attempt: unknown;
  expected: { code: string };
};

describe("semantic admission against the shared corpus", () => {
  for (const path of [
    "invalid/semantic/cross-reference-and-authoring.json",
    "invalid/semantic/group-structure.json",
  ]) {
    const corpus = readJson(path) as { format: string; cases: Case[] };
    const batch = corpus.format === "convex-crdt-semantic-batch-invalid/v1";
    it(path, () => {
      expect(corpus.cases.length).toBeGreaterThan(0);
      for (const vector of corpus.cases) {
        const attempt = batch ? (vector.attempt as unknown[]) : [vector.attempt];
        const scenario = {
          epoch: vector.epoch,
          containers: vector.containers,
          groups: [...vector.accepted, ...attempt],
        } as Parameters<typeof validate>[0];
        expect(validate(scenario), `${path} :: ${vector.name}`).toEqual({
          status: "rejected",
          code: vector.expected.code,
        });
      }
    });
  }
});
