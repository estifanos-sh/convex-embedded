import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { validate } from "../../testkit/merge/validate.js";

const protocol = new URL("../../../../../protocol/merge/", import.meta.url);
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

describe("semantic admission oracle against the shared corpus", () => {
  for (const path of [
    "invalid/semantic/cross-reference-and-authoring.json",
    "invalid/semantic/group-structure.json",
  ]) {
    const corpus = readJson(path) as { cases: Case[] };
    const batch = path.endsWith("group-structure.json");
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
