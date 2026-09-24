import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "vitest";

test.each([
  { name: "escaped", literal: String.raw`"quoted\"//VALUE"` },
  { name: "raw", literal: String.raw`r##"quoted"//VALUE"##` },
])("$name production literal contents rotate the contract", ({ literal }) => {
  const ids = ["one", "two"].map((value) => {
    const result = spawnSync(
      process.execPath,
      [
        "packages/embedded/scripts/contract.ts",
        "--print-contract-ids",
        "--test-source-mutation",
        "crates/merge/src/engine/tree_read.rs",
        "use std::collections::HashMap;",
        `use std::collections::HashMap;\nconst VALUE: &str = ${literal.replace("VALUE", value)};`,
      ],
      { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
    );
    expect(result.stderr).toBe("");
    expect(result.status).toBe(0);
    return JSON.parse(result.stdout) as { mobile: string; storage: string };
  });
  expect(ids[0]!.storage).not.toBe(ids[1]!.storage);
  expect(ids[0]!.mobile).not.toBe(ids[1]!.mobile);
});

test.each([
  {
    name: "an implementation after a test-only field",
    file: "crates/merge/src/engine/tree_read.rs",
    before: "self.nodes.get(node).map(|index| &self.entries[*index])",
    after: "self.nodes.get(node).filter(|_| false).map(|index| &self.entries[*index])",
  },
  {
    name: "production fields after an out-of-line test module",
    file: "crates/merge/src/engine/tree.rs",
    before: "operations: BTreeMap<Priority, OpRef>",
    after: "operations: HashMap<Priority, OpRef>",
  },
])("the contract covers $name", ({ file, before, after }) => {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      file,
      before,
      after,
    ],
    { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
  );
  expect(result.stderr).toContain("Generated contract drift:");
  expect(result.status).toBe(1);
});

test.each([
  {
    name: "a tree read comment",
    before: "pub struct TreeRead {",
    after: "// Contract comment-only control.\npub struct TreeRead {",
  },
  {
    name: "a comment containing a test module declaration",
    before: "pub struct TreeRead {",
    after: "// #[cfg(test)] mod phantom {\npub struct TreeRead {",
  },
  {
    name: "an inline test module with quoted and commented braces",
    before: "impl TreeRead {",
    after: `#[cfg(test)]
mod contract_scanner {
    const RAW: &str = r#"} #[cfg(test)] mod phantom {"#;
    const CHARACTER: char = '}';
    // }
    /* { /* } */ } */
}
impl TreeRead {`,
  },
])("$name does not rotate the contract", ({ before, after }) => {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      "crates/merge/src/engine/tree_read.rs",
      before,
      after,
    ],
    { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
  );
  expect(result.stderr).toBe("");
  expect(result.status).toBe(0);
});

test("a hand-edited transport validator pin is drift", () => {
  const cwd = resolve(import.meta.dirname, "../../../..");
  const pinned = /"pushReturns": "(sha256:[0-9a-f]{64})"/.exec(
    readFileSync(resolve(cwd, "protocol/embedded.json"), "utf8"),
  )?.[1];
  expect(pinned).toBeDefined();
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--check",
      "--test-source-mutation",
      "protocol/embedded.json",
      `"pushReturns": "${pinned}"`,
      `"pushReturns": "sha256:${"0".repeat(64)}"`,
    ],
    { cwd, encoding: "utf8" },
  );
  expect(result.stderr).toBe(
    `Generated contract drift: ${resolve(cwd, "protocol/embedded.json")}\n`,
  );
  expect(result.status).toBe(1);
}, 60_000);

const wireId = (mutation?: readonly [string, string, string]) => {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--print-contract-ids",
      ...(mutation === undefined ? [] : ["--test-source-mutation", ...mutation]),
    ],
    { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
  );
  expect(result.stderr).toBe("");
  expect(result.status).toBe(0);
  return (JSON.parse(result.stdout) as { wire: string }).wire;
};

const storageId = (after?: string) => {
  const result = spawnSync(
    process.execPath,
    [
      "packages/embedded/scripts/contract.ts",
      "--print-contract-ids",
      ...(after === undefined
        ? []
        : [
            "--test-source-mutation",
            "packages/embedded/src/storage/native.ts",
            "export interface NativeClock {\n  read(): number;",
            after,
          ]),
    ],
    { cwd: resolve(import.meta.dirname, "../../../.."), encoding: "utf8" },
  );
  expect(result.stderr).toBe("");
  expect(result.status).toBe(0);
  return (JSON.parse(result.stdout) as { storage: string }).storage;
};

test("a binding declaration edit rotates the storage contract", () => {
  expect(storageId("export interface NativeClock {\n  read(): bigint;")).not.toBe(storageId());
}, 60_000);

test("a binding declaration comment and whitespace do not rotate the storage contract", () => {
  expect(storageId("export interface NativeClock {\n  // control\n  read():   number;")).toBe(
    storageId(),
  );
}, 60_000);

test.each([
  {
    name: "the admission chain law",
    file: "packages/embedded/src/component/merge/admission.ts",
    before: 'own?.counter === counter - 1n ? undefined : "actorChain"',
    after: 'own?.counter === counter ? undefined : "actorChain"',
  },
  {
    name: "the effect log",
    file: "packages/embedded/src/component/merge/effect.ts",
    before: "return this.#log(field, after).take(limit);",
    after: "return this.#log(field, after).take(limit + 1);",
  },
  {
    name: "the commit's rebase verdict",
    file: "packages/embedded/src/component/commit.ts",
    before: 'code: "EMBEDDED_REBASE",',
    after: 'code: "EMBEDDED_REJECTED",',
  },
  {
    name: "the restore epoch",
    file: "packages/embedded/src/component/revision.ts",
    before: "field ? field.epoch + 1 :",
    after: "field ? field.epoch + 2 :",
  },
  {
    name: "the push settlement",
    file: "packages/embedded/src/server/push.ts",
    before: 'if (code === "EMBEDDED_INADMISSIBLE") {',
    after: 'if (code === "EMBEDDED_REJECTED") {',
  },
  {
    name: "the causal height",
    file: "packages/embedded/src/merge/clock.ts",
    before: "return { height: maximum + 1n, dependencies };",
    after: "return { height: maximum + 2n, dependencies };",
  },
  {
    name: "a semantic law fixture verdict",
    file: "protocol/merge/invalid/semantic/cross-reference-and-authoring.json",
    before: '"code": "unknownDependency",',
    after: '"code": "unknownReference",',
  },
])(
  "$name rotates the hosted contract",
  ({ file, before, after }) => {
    expect(wireId([file, before, after])).not.toBe(wireId());
  },
  60_000,
);

test.each([
  {
    name: "an admission comment",
    file: "packages/embedded/src/component/merge/admission.ts",
    before: 'own?.counter === counter - 1n ? undefined : "actorChain"',
    after: '/* control */ own?.counter === counter - 1n ? undefined : "actorChain"',
  },
  {
    name: "law fixture whitespace",
    file: "protocol/merge/invalid/semantic/cross-reference-and-authoring.json",
    before: '"code": "unknownDependency",',
    after: '"code":    "unknownDependency",',
  },
])(
  "$name does not rotate the hosted contract",
  ({ file, before, after }) => {
    expect(wireId([file, before, after])).toBe(wireId());
  },
  60_000,
);
