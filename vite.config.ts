import { fileURLToPath } from "node:url";

import { defineConfig } from "vite-plus";

// An explicit path outranks the `tsgolint` vite-plus bundles, so type-aware rules and type errors run on tsrs.
process.env.OXLINT_TSGOLINT_PATH = fileURLToPath(
  new URL("./node_modules/.bin/tsrs-lint", import.meta.url),
);

const ignorePatterns = [
  ".agents/**",
  ".amp/**",
  ".claude/**",
  "**/convex/_generated/**",
  "packages/embedded/src/component/_generated/**",
  "lean/fixtures/**",
];

// Read time through `lib/time.ts` (AGENTS.md, "Time").
const clock = [
  { object: "Date", property: "now" },
  { object: "performance", property: "timeOrigin" },
  { object: "performance", property: "now" },
];

// React Native's Hermes has no change-array-by-copy methods: a call throws "undefined is not a
// function" on iOS and Android. Copy, then sort, reverse or splice.
const copies = ["toSorted", "toReversed", "toSpliced"].map((property) => ({
  property,
  message: "Hermes has no change-array-by-copy methods; copy and sort, reverse or splice instead.",
}));

// React Native's `Blob` (react-native 0.88 `Libraries/Blob/Blob.js`) has no `arrayBuffer` or
// `stream`; the store reads a host's Blobs through its `BlobSurface` (`storage/blobs.ts` for the
// File API hosts, `native/blobs.ts` natively).
const hermes = [
  { property: "arrayBuffer" },
  { property: "stream" },
  { object: "Object", property: "groupBy" },
].map((entry) => ({
  ...entry,
  message: "Code the React Native host reaches calls an API React Native or its Hermes lacks.",
}));

// Code the React Native host never reaches: the browser, Node, Bun, the bundler and the deployment.
const unreached = [
  "packages/embedded/src/storage/blobs.ts",
  "packages/embedded/src/browser/**",
  "packages/embedded/src/node/**",
  "packages/embedded/src/bun/**",
  "packages/embedded/src/bundler/**",
  "packages/embedded/src/component/**",
  "packages/embedded/src/server/**",
];

export default defineConfig({
  fmt: {
    ignorePatterns,
  },
  lint: {
    ignorePatterns,
    options: { typeAware: true, typeCheck: true },
    jsPlugins: ["./tools/lint/shape.ts"],
    overrides: [
      {
        files: ["packages/embedded/src/**"],
        rules: {
          "no-restricted-properties": ["error", ...clock, ...copies, ...hermes],
          "shape/no-untyped-error": "error",
        },
      },
      {
        files: unreached,
        rules: {
          "no-restricted-properties": ["error", ...clock, ...copies],
        },
      },
      {
        files: [
          "demos/notes/convex/**",
          "demos/notes/local/**",
          "demos/notes/lib/**",
          "demos/notes/native/**",
        ],
        rules: {
          "no-restricted-properties": ["error", ...copies],
        },
      },
      {
        files: ["packages/*/src/**"],
        rules: {
          "shape/no-namespace-object": "error",
        },
      },
      {
        // The compatibility gate's rows probe what Convex's runtime does with code a linter would
        // refuse: floating promises, endless loops, thrown non-errors, untyped documents.
        files: ["crates/runtime/gate/**"],
        rules: {
          "eslint/no-unused-expressions": "off",
          "eslint/no-empty": "off",
          "eslint/no-constant-condition": "off",
          "eslint/no-eval": "off",
          "typescript/await-thenable": "off",
          "typescript/no-base-to-string": "off",
          "typescript/no-floating-promises": "off",
          "typescript/no-implied-eval": "off",
          "typescript/no-unsafe-assignment": "off",
          "typescript/no-unsafe-call": "off",
          "typescript/no-unsafe-member-access": "off",
          "typescript/no-unsafe-return": "off",
          "typescript/only-throw-error": "off",
          "typescript/require-array-sort-compare": "off",
          "typescript/restrict-template-expressions": "off",
          "typescript/unbound-method": "off",
          "unicorn/no-single-promise-in-promise-methods": "off",
          "unicorn/no-thenable": "off",
          "unicorn/no-unnecessary-await": "off",
        },
      },
      {
        // The device pack's shim is Convex's runtime: it reads the run's clock, which the engine
        // freezes, through `Date.now` and `performance`, and throws the plain errors Convex's
        // globals throw, as an application's code would.
        files: [
          "packages/embedded/src/runtime/globals/**",
          "packages/embedded/src/runtime/context/**",
          "packages/embedded/src/runtime/engine.ts",
          "packages/embedded/src/runtime/registry.ts",
          "packages/embedded/src/runtime/devtools.ts",
        ],
        rules: {
          "no-restricted-properties": "off",
          "shape/no-untyped-error": "off",
          "typescript/no-base-to-string": "off",
          "typescript/unbound-method": "off",
        },
      },
      {
        // The walker counts the engine's work by wrapping prototype methods it keeps and restores.
        files: ["packages/embedded/bench/walker/**"],
        rules: { "typescript/unbound-method": "off" },
      },
      {
        // TypeScript holds unused names in the package's project (`noUnusedLocals`,
        // `noUnusedParameters`), and counts the `{@link}` that cites a spec rule as a use of its
        // import, which this rule does not (oxc-project/oxc#24996).
        files: ["packages/embedded/src/**", "packages/embedded/bench/**"],
        rules: { "eslint/no-unused-vars": "off" },
      },
      {
        // The worker runs this function's own source, so its native import is built from text.
        files: ["packages/embedded/src/bundler/evaluate.ts"],
        rules: { "typescript/no-implied-eval": "off" },
      },
      {
        files: ["packages/embedded/src/component/time.ts"],
        rules: {
          "no-restricted-properties": ["error", ...copies],
        },
      },
      {
        files: ["packages/embedded/src/lib/entropy.ts", "packages/embedded/src/lib/time.ts"],
        rules: {
          "no-restricted-properties": ["error", ...copies, ...hermes],
        },
      },
      {
        files: ["packages/embedded/src/lib/error.ts"],
        rules: {
          "shape/no-untyped-error": "off",
        },
      },
    ],
  },
  run: {
    tasks: {
      // The Shape rules oxlint does not hold (`sgconfig.yml`: Rust, and TypeScript's with their
      // baselines of debt), the docs' links and samples, every tracked file's citations of the
      // spec and engineering rules, each rule live and its `checked` and `lean` names declared, and
      // the governed code's prose comments held to `tools/spec/baseline.json`.
      shape: {
        command: "ast-grep test --skip-snapshot-tests && ast-grep scan && node tools/citations.ts",
      },
      // The external trees the crates compile (`tools/sources.ts`); the build scripts never download.
      sources: {
        command: "node tools/build.ts sources",
        cache: { env: ["CONVEX_EMBEDDED_SOURCES"] },
      },
      lint: { command: "vp check" },
      generated: { command: "node tools/generate.ts --check" },
      // The spec's citations (`tools/spec`): tsrs, the Rust port of TypeScript 7.1, maps each spec and engineering file to
      // its rules, so a rule a `.ts` import or a `.rs` comment cites and the file does not hold
      // fails here.
      spec: {
        command: "tsrs -p tsconfig.spec.json --runExternalCode",
        cache: {
          input: [
            "tsconfig.spec.json",
            "pnpm-lock.yaml",
            "docs/spec/**",
            "docs/engineering/**",
            "tools/spec/*.ts",
            "crates/**/*.rs",
            "packages/embedded/tsconfig.json",
            "packages/embedded/src/**",
            "packages/platforms/react-native/specs/**",
            "packages/embedded/bench/**",
          ],
        },
      },
      rustfmt: { command: "cargo fmt --check" },
      // Stock iroh, iroh-relay and their tokio are `bench/peer`'s alone (`bench-peer
      // endpoint`); no shipped crate, and no other bench crate, may depend on them. The bench's
      // software passkey (`packages/embedded/bench/scale/passkey.ts`) is named by no shipped tree
      // either, which `tools/build.ts` also refuses.
      engines: {
        dependsOn: ["sources"],
        cache: { env: ["CONVEX_EMBEDDED_SOURCES"] },
        command:
          "mkdir -p target && cargo tree --workspace --exclude bench-peer --all-features -e normal,build --prefix none > target/engines.tree && ! grep -E '^(tokio|iroh|iroh-relay) ' target/engines.tree && { git grep -nE 'bench/scale/passkey' -- packages/embedded/src packages/swift packages/kotlin packages/platforms demos/notes; test $? -eq 1; }",
      },
      clippy: {
        dependsOn: ["sources"],
        cache: { env: ["CONVEX_EMBEDDED_SOURCES"] },
        command: [
          "cargo clippy --workspace --all-targets --locked",
          "cargo clippy --workspace --all-targets --locked --all-features",
          "node tools/build.ts clippy",
        ],
      },
      // The keyed register's Lean model (`lean/`) and the spec's machines (`lean/Spec`, emitted by
      // `tools/spec/emit.ts`): every theorem compiles, none left to `sorry` or trusted to
      // `native_decide`'s compiled evaluation.
      lean: {
        command:
          "! grep -rnwE 'sorry|native_decide' lean/Main.lean lean/Oracle lean/Embedded.lean lean/Embedded lean/Spec.lean lean/Spec && cd lean && lake build Embedded Spec oracle",
        cache: {
          input: [
            "lean/**/*.lean",
            "lean/lakefile.lean",
            "lean/lake-manifest.json",
            "lean/lean-toolchain",
          ],
          // How many proofs `lake` checks at once, which `tools/land.ts` sets for the machine.
          untrackedEnv: ["LEAN_NUM_THREADS"],
        },
      },
      // The crate half of `no-core-async` (`deny.toml`): no executor or channel crate ships.
      bans: { command: "cargo deny check bans" },
      // Every dependency a crate declares is named in its source. `cargo::unused_dependencies`
      // (root `Cargo.toml`) reports nothing on this nightly, so this is what enforces it.
      deps: { command: "cargo machete" },
      // Type-checks the Swift and Kotlin libraries against the core's header and wire types
      // (`tools/build.ts hosts`, which finds the JDK and the Android SDK).
      hosts: {
        command: "node tools/build.ts hosts",
        cache: {
          input: [
            "tools/build.ts",
            "packages/swift/Sources/**",
            "packages/swift/Package.swift",
            "packages/kotlin/**",
            "!packages/kotlin/build/**",
            "!packages/kotlin/.gradle/**",
            "!packages/kotlin/plugin/build/**",
            "!packages/kotlin/plugin/.gradle/**",
            "!packages/kotlin/plugin/.kotlin/**",
            "crates/host/include/**",
          ],
        },
      },
      // Every static check: its parts run concurrently and cache apart.
      checks: {
        command: "true",
        dependsOn: [
          "lint",
          "shape",
          "dead",
          "dupes",
          "generated",
          "spec",
          "rustfmt",
          "engines",
          "clippy",
          "bans",
          "deps",
          "hosts",
          "lean",
        ],
      },
      // Unused files, exports and types, layer boundaries, and the production graph.
      dead: {
        command:
          "fallow dead-code --unused-files --unused-exports --unused-types --fail-on-issues && fallow architecture --boundaries --fail-on-issues && fallow dead-code --unused-files --unused-exports --production --fail-on-issues && fallow dead-code --unused-exports --include-entry-exports --production --type-aware --file demos/notes/convex/_embedded/contract.ts --fail-on-issues",
        cache: false,
      },
      // No clone lands and duplication only shrinks (AGENTS.md, Reuse, never copy).
      dupes: {
        command: "node tools/dupes.ts",
        cache: false,
      },
    },
  },
  staged: {
    "*": "vp check --fix",
  },
});
