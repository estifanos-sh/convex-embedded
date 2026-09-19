import { readFileSync } from "node:fs";

import { expect, test } from "vitest";

const contract = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/merge/binding/native-authoring.json", import.meta.url),
    "utf8",
  ),
) as Record<string, unknown>;

test("every platform acquires one stateless Rust command-plan execution", () => {
  expect(contract).toMatchObject({
    authoring: {
      entry: "field.group.create",
      builder: "synchronous-typed-command-plan",
      mutators: "uniform-plan-scoped-families-explicit-target",
      fieldHandleMutators: "forbidden",
      writeShape: "no-group-property",
      asyncBuilder: "forbidden",
    },
    execution: {
      binding: "mergeFieldAuthorExecute",
      failure: "promise-rejection-no-update-no-result-no-author-state-consumption",
      rawBytes: "not-public",
    },
  });
  expect(contract.platforms).toEqual({
    browser: {
      binding: "worker-wasm",
      requests: 1,
      callerWasm: "forbidden",
      capsule: "forbidden",
      reservation: "forbidden",
      close: "forbidden",
    },
    node: {
      binding: "native-worker",
      requests: 1,
      capsule: "forbidden",
      reservation: "forbidden",
      close: "forbidden",
    },
    expo: {
      binding: "native-jsi",
      requests: 1,
      capsule: "forbidden",
      reservation: "forbidden",
      close: "forbidden",
    },
    ios: {
      binding: "native-jsi",
      requests: 1,
      capsule: "forbidden",
      reservation: "forbidden",
      close: "forbidden",
    },
    android: {
      binding: "native-jsi",
      requests: 1,
      capsule: "forbidden",
      reservation: "forbidden",
      close: "forbidden",
    },
  });
});

test("the plan result resolves only declared plain projections after execution", () => {
  expect(contract.dependencies).toEqual({
    planSlots: "private-typed-symbols",
    allowed: ["container", "operation", "element", "node", "scalar", "position"],
    wire: "slot-reference-only",
    valueProjection: "plain-record-array-and-resolved-id-results-only",
    planHandles: "not-results",
  });
  expect(contract.authoring).toMatchObject({
    result: {
      id: "copied-group-token",
      result: "restricted-plain-projection-resolved-after-execute",
    },
    retention: "builder-and-plan-symbols-cannot-escape-callback",
    surface: {
      containerCreate: "g.container.create(kind)",
      mapAssign: "g.map.assign({target,key,value})",
      textInsert: "g.text.insert({target,at,text})",
      treeInsert: "g.tree.insert({target,parent,at,value})",
    },
  });
});
