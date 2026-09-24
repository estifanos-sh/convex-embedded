import { describe, expect, it } from "vitest";

import type { Scenario } from "../../../src/merge/model.js";
import { State } from "../../../src/merge/state.js";
import { mergeFixtures, readMergeFixture } from "../../testkit/merge/fixture.js";

/**
 * Drives the production merge engine against the semantic corpus.
 *
 * Every case is checked under every delivery order it declares, because convergence is the claim:
 * a replica that received the same groups in a different sequence must reach the same state. The
 * prefixes are checked too, since those are where the corpus records what a partial delivery may
 * expose.
 */

describe("merge engine against the semantic corpus", () => {
  for (const path of mergeFixtures("cases")) {
    it(path, () => {
      const scenario = readMergeFixture<
        Scenario & {
          deliveries: string[][];
          prefixes?: { delivery: string[]; expected: unknown }[];
          expected: unknown;
        }
      >(path);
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
