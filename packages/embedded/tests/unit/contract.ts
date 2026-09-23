import { spawnSync } from "node:child_process";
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
