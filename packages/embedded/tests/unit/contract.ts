import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { beforeAll, describe, expect, test } from "vitest";

const cwd = resolve(import.meta.dirname, "../../../..");

interface Mutation {
  readonly file: string;
  readonly before: string;
  readonly after: string;
}

interface Ids {
  readonly wire: string;
  readonly browser: string;
  readonly mobile: string;
  readonly storage: string;
}

/**
 * Every case's contract IDs, answered by one run of the contract script. Each case used to spawn
 * the script on its own and raced the default test timeout under load; one batch pays the startup
 * once, and its hook carries a timeout sized for a loaded machine rather than a measured one.
 */
class Contracts {
  readonly #mutations: Mutation[] = [];
  #answered: { baseline: Ids; mutations: Ids[] } | undefined;

  /** The IDs `mutation` yields, once the batch has run. */
  of(mutation: Mutation): () => Ids {
    const at = this.#mutations.push(mutation) - 1;
    return () => {
      const ids = this.#answered?.mutations[at];
      if (ids === undefined) throw new Error("the contract batch has not run");
      return ids;
    };
  }

  get baseline(): Ids {
    if (this.#answered === undefined) throw new Error("the contract batch has not run");
    return this.#answered.baseline;
  }

  run(): void {
    const result = spawnSync(
      process.execPath,
      [
        "packages/embedded/scripts/contract.ts",
        "--test-source-mutations",
        JSON.stringify(this.#mutations),
      ],
      { cwd, encoding: "utf8" },
    );
    expect(result.stderr).toBe("");
    expect(result.status).toBe(0);
    this.#answered = JSON.parse(result.stdout) as { baseline: Ids; mutations: Ids[] };
  }
}

const contracts = new Contracts();
const BATCH_TIMEOUT = 600_000;

const literal = (value: string, text: string) =>
  contracts.of({
    file: "crates/merge/src/engine/tree_read.rs",
    before: "use std::collections::HashMap;",
    after: `use std::collections::HashMap;\nconst VALUE: &str = ${text.replace("VALUE", value)};`,
  });

const literals = [
  { name: "escaped", literal: String.raw`"quoted\"//VALUE"` },
  { name: "raw", literal: String.raw`r##"quoted"//VALUE"##` },
].map(({ name, literal: text }) => ({
  name,
  one: literal("one", text),
  two: literal("two", text),
}));

const covered = [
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
].map((mutation) => ({ name: mutation.name, ids: contracts.of(mutation) }));

const inert = [
  {
    name: "a tree read comment",
    file: "crates/merge/src/engine/tree_read.rs",
    before: "pub struct TreeRead {",
    after: "// Contract comment-only control.\npub struct TreeRead {",
  },
  {
    name: "a comment containing a test module declaration",
    file: "crates/merge/src/engine/tree_read.rs",
    before: "pub struct TreeRead {",
    after: "// #[cfg(test)] mod phantom {\npub struct TreeRead {",
  },
  {
    name: "an inline test module with quoted and commented braces",
    file: "crates/merge/src/engine/tree_read.rs",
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
  {
    name: "a device member schema comment",
    file: "crates/storage/src/field/member.rs",
    before: '(Some("bigint"), CanonicalValue::Integer { .. })',
    after: '(Some("bigint"), /* control */ CanonicalValue::Integer   { .. })',
  },
  {
    name: "a testkit function",
    file: "crates/storage/src/store/testkit.rs",
    before: 'contract.bootstrap_layout_hash = "0".repeat(64);',
    after: 'contract.bootstrap_layout_hash = "1".repeat(64);',
  },
  {
    name: "a testkit re-export",
    file: "crates/storage/src/lib.rs",
    before: "pub use store::testkit;",
    after: "pub use store::testkit as kit;",
  },
  {
    name: "a test-only work counter in a production function",
    file: "crates/merge/src/engine/tree_read.rs",
    before: ".fetch_add(1, std::sync::atomic::Ordering::Relaxed);",
    after: ".fetch_add(2, std::sync::atomic::Ordering::Relaxed);",
  },
  {
    name: "a test-only thread_local! block",
    file: "crates/merge/src/engine/contributions.rs",
    before: "static SAW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };",
    after: "static SAW: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };",
  },
  {
    name: "a test-only macro_rules! definition",
    file: "crates/merge/src/engine/contributions.rs",
    before: "#[cfg(test)]\nthread_local! {",
    after:
      "#[cfg(test)]\nmacro_rules! probe {\n    () => { 1; };\n}\n#[cfg(test)]\nthread_local! {",
  },
  {
    name: "a file only a test module declares",
    file: "crates/merge/src/engine/text_work.rs",
    before: "pub(super) struct TextWork {",
    after: "pub(crate) struct TextWork {",
  },
].map((mutation) => ({ name: mutation.name, ids: contracts.of(mutation) }));

const NATIVE_CLOCK = "export interface NativeClock {\n  read(): number;";
const storage = {
  rotated: contracts.of({
    file: "packages/embedded/src/storage/native.ts",
    before: NATIVE_CLOCK,
    after: "export interface NativeClock {\n  read(): bigint;",
  }),
  spaced: contracts.of({
    file: "packages/embedded/src/storage/native.ts",
    before: NATIVE_CLOCK,
    after: "export interface NativeClock {\n  // control\n  read():   number;",
  }),
};

const hostedRotations = [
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
    name: "the context leaf bound",
    file: "packages/embedded/src/merge/clock.ts",
    before: 'if (count > MAX_CONTEXT_LEAVES) refuse("nonCanonical");',
    after: 'if (count > MAX_CONTEXT_LEAVES) refuse("limitExceeded");',
  },
  {
    name: "the clock trie's empty-subtree hash",
    file: "packages/embedded/src/merge/clock.ts",
    before: "hash = sha256Sync(Uint8Array.of(2, depth));",
    after: "hash = sha256Sync(Uint8Array.of(4, depth));",
  },
  {
    name: "the hosted member schema",
    file: "packages/embedded/src/merge/member.ts",
    before: 'return value.kind === "number" || value.kind === "bigint";',
    after: 'return value.kind === "number";',
  },
  {
    name: "a semantic law fixture verdict",
    file: "protocol/merge/invalid/semantic/cross-reference-and-authoring.json",
    before: '"code": "unknownDependency",',
    after: '"code": "unknownReference",',
  },
].map((mutation) => ({ name: mutation.name, ids: contracts.of(mutation) }));

const hostedInert = [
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
  {
    name: "a context comment",
    file: "packages/embedded/src/merge/clock.ts",
    before: 'if (count > MAX_CONTEXT_LEAVES) refuse("nonCanonical");',
    after: '/* control */ if (count > MAX_CONTEXT_LEAVES)   refuse("nonCanonical");',
  },
  {
    name: "a clock trie comment",
    file: "packages/embedded/src/merge/clock.ts",
    before: "hash = sha256Sync(Uint8Array.of(2, depth));",
    after: "// control\n      hash = sha256Sync(Uint8Array.of(2,   depth));",
  },
  {
    name: "a hosted member schema comment",
    file: "packages/embedded/src/merge/member.ts",
    before: 'return value.kind === "number" || value.kind === "bigint";',
    after: '/* control */ return value.kind === "number"   || value.kind === "bigint";',
  },
].map((mutation) => ({ name: mutation.name, ids: contracts.of(mutation) }));

const storageRotations = [
  {
    name: "a production function after a test-only thread_local! block",
    file: "crates/merge/src/engine/contributions.rs",
    before: "    later.saw(earlier)\n",
    after: "    earlier.saw(later)\n",
  },
  {
    name: "a production thread_local! block",
    file: "crates/merge/src/checkpoint.rs",
    before: "std::cell::RefCell::new(std::collections::HashMap::new());",
    after: "std::cell::RefCell::new(std::collections::HashMap::with_capacity(1));",
  },
  {
    name: "the production caller of a testkit function",
    file: "crates/storage/src/store/core.rs",
    before:
      '"the active contract does not match the current exact physical layout; the store was preserved"',
    after: '"the active contract does not match the current layout; the store was preserved"',
  },
  {
    name: "the device member schema",
    file: "crates/storage/src/field/member.rs",
    before: '(Some("bigint"), CanonicalValue::Integer { .. })',
    after: '(Some("bigint"), CanonicalValue::Float { .. })',
  },
].map((mutation) => ({ name: mutation.name, ids: contracts.of(mutation) }));

describe("contract IDs", () => {
  beforeAll(() => contracts.run(), BATCH_TIMEOUT);

  test.each(literals)("$name production literal contents rotate the contract", ({ one, two }) => {
    expect(one().storage).not.toBe(two().storage);
    expect(one().mobile).not.toBe(two().mobile);
  });

  test.each(covered)("the contract covers $name", ({ ids }) => {
    expect(ids()).not.toEqual(contracts.baseline);
  });

  test.each(inert)("$name does not rotate the contract", ({ ids }) => {
    expect(ids()).toEqual(contracts.baseline);
  });

  test("a binding declaration edit rotates the storage contract", () => {
    expect(storage.rotated().storage).not.toBe(contracts.baseline.storage);
  });

  test("a binding declaration comment and whitespace do not rotate the storage contract", () => {
    expect(storage.spaced().storage).toBe(contracts.baseline.storage);
  });

  test.each(hostedRotations)("$name rotates the hosted contract", ({ ids }) => {
    expect(ids().wire).not.toBe(contracts.baseline.wire);
  });

  test.each(hostedInert)("$name does not rotate the hosted contract", ({ ids }) => {
    expect(ids().wire).toBe(contracts.baseline.wire);
  });

  test.each(storageRotations)("$name rotates the storage contract", ({ ids }) => {
    expect(ids().storage).not.toBe(contracts.baseline.storage);
  });
});

test(
  "a hand-edited transport validator pin is drift",
  () => {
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
  },
  BATCH_TIMEOUT,
);
