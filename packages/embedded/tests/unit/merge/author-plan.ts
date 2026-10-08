import { decodeCommands } from "../../../src/merge/commands";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Plan, type PlanScalarRun } from "../../../src/merge/plan";
import { Token } from "../../../src/merge/token";
import { settings } from "../../testkit/merge/history";
import { forged } from "../../testkit/value";

test("symbols cannot cross plan callbacks and Unicode text uses scalar offsets", () => {
  const first = new Plan<"map">("map");
  const text = first.group.text();
  const second = new Plan<"map">("map");

  expect(() =>
    second.group.map.assign({ target: second.group.root, key: "body", value: text }),
  ).toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  const unicode = new Plan<"text">("text");
  expect(
    unicode.group.text.insert({ target: unicode.group.root, at: { type: "start" }, text: "A🧪" })
      .scalarCount,
  ).toBe(2);
});

/**
 * A selection is bounded by the 65,536 scalars a retraction may cover, which the engines judge,
 * never by its runs: one run per insertion of a text typed a character at a time plans as one
 * command. A selection of nothing is no retraction.
 */
test("a plan retracts a selection of any number of runs, and refuses a selection of none", async () => {
  const scope = { lineage: new Uint8Array(32).fill(7) };
  await hegel.testAsync((tc) => {
    const runs = tc.draw(gs.integers({ minValue: 4_097, maxValue: 8_192 }));
    const plan = new Plan<"text">("text");
    const scalars = Array.from({ length: runs }, (_, at) => {
      const operation = new Uint8Array(26).fill(0x33, 0, 16);
      new DataView(operation.buffer).setUint32(20, at);
      return {
        operationId: Token.identity("operation", scope, operation),
        scalarOffset: 0,
        count: 1,
      };
    });
    plan.group.text.retract({ target: plan.group.root, scalars: forged<PlanScalarRun[]>(scalars) });
    const [command] = decodeCommands(plan.encode()).commands;
    expect(command?.type === "textRetract" ? command.scalars : []).toHaveLength(runs);
    expect(() =>
      new Plan<"text">("text").group.text.retract({ target: plan.group.root, scalars: [] }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  }, settings(4));
});
