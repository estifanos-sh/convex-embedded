import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import type { Scenario } from "../../../src/merge/model.js";
import { State } from "../../../src/merge/state.js";

/**
 * Drives the production merge engine against the semantic corpus.
 *
 * Every case is checked under every delivery order it declares, because convergence is the claim:
 * a replica that received the same groups in a different sequence must reach the same state. The
 * prefixes are checked too, since those are where the corpus records what a partial delivery may
 * expose.
 */
const protocol = new URL("../../../../../protocol/merge/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8"));
const manifest = readJson("manifest.json") as { cases: { path: string }[] };

describe("merge engine against the semantic corpus", () => {
  for (const { path } of manifest.cases) {
    it(path, () => {
      const scenario = readJson(path) as Scenario & {
        deliveries: string[][];
        prefixes?: { delivery: string[]; expected: unknown }[];
        expected: unknown;
      };
      for (const delivery of scenario.deliveries) {
        expect(
          new State(scenario).materialize(delivery).table,
          `${path} ${delivery.join(",")}`,
        ).toEqual(scenario.expected);
      }
      for (const prefix of scenario.prefixes ?? []) {
        expect(
          new State(scenario).materialize(prefix.delivery).table,
          `${path} prefix ${prefix.delivery.join(",")}`,
        ).toEqual(prefix.expected);
      }
    });
  }
});
