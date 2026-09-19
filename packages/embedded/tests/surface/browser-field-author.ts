import { readFileSync } from "node:fs";

import { expect, test } from "vitest";

import { WorkerCommand } from "../../src/browser/protocol";

const contract = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/merge/binding/native-authoring.json", import.meta.url),
    "utf8",
  ),
) as Record<string, unknown>;

test("browser acquisition requires one stateless Execute(plan) worker request", () => {
  expect(contract).toMatchObject({
    execution: {
      binding: "mergeFieldAuthorExecute",
      request: "one-command-plan",
      authority: "rust-sole-semantic-author",
      atomicity: "all-commands-or-no-authored-update",
    },
    platforms: {
      browser: {
        binding: "worker-wasm",
        requests: 1,
        callerWasm: "forbidden",
        capsule: "forbidden",
        reservation: "forbidden",
        close: "forbidden",
      },
    },
  });
  const commands = WorkerCommand as Record<string, unknown>;
  expect(commands.MergeFieldAuthorExecute).toEqual(expect.any(Number));
  expect(commands).not.toHaveProperty("MergeFieldAuthorOpen");
  expect(commands).not.toHaveProperty("MergeFieldAuthorValidate");
  expect(commands).not.toHaveProperty("MergeFieldAuthorClose");
});

test("authoring plan carries every native verb and only stable relative positions", () => {
  expect(contract.supported).toEqual([
    "container.create",
    "register.assign",
    "count.add",
    "set.add",
    "set.retract",
    "map.assign",
    "map.retract",
    "sequence.insert",
    "sequence.move",
    "sequence.retract",
    "tree.insert",
    "tree.move",
    "tree.retract",
    "text.insert",
    "text.retract",
    "text.mark.assign",
    "text.mark.retract",
    "group.visibility.assign",
  ]);
  expect(contract.positions).toEqual({
    forms: ["start", "end", "before", "after"],
    textAnchor: "scalar",
    sequenceAnchor: "placementId",
    treeAnchor: "sibling-placementId",
    treeParent: "explicit",
    planNumericIndex: "forbidden",
    readCapture: "asynchronous-index-to-stable-position",
    historicalAnchors: "retracted-hidden-losing-traversable",
    fallback: "forbidden",
    fallbackForbiddenFor: ["unknown", "physically-unavailable", "wrong-scope", "wrong-parent"],
    resolution: "rust-validates-scope-membership-and-resolves-relative-intent",
  });
});
