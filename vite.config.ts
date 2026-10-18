import { defineConfig } from "vite-plus";

const ignorePatterns = [
  ".agents/**",
  ".claude/**",
  "**/convex/_generated/**",
  "packages/embedded/src/component/_generated/**",
];

// Read time through `lib/time.ts` (AGENTS.md, "Time").
const clock = [
  { object: "Date", property: "now" },
  { object: "performance", property: "timeOrigin" },
];

// React Native's Hermes has no change-array-by-copy methods: a call throws "undefined is not a
// function" on iOS and Android. Copy, then sort, reverse or splice.
const copies = ["toSorted", "toReversed", "toSpliced"].map((property) => ({
  property,
  message: "Hermes has no change-array-by-copy methods; copy and sort, reverse or splice instead.",
}));

// React Native's `Blob` (react-native 0.86 `Libraries/Blob/Blob.js`) has no `arrayBuffer` or
// `stream`; the store reads a host's Blobs through its `BlobSurface` (`storage/blobs.ts` for the
// File API hosts, `expo/blobs.ts` natively). Hermes as React Native 0.86 ships it (250829098) has
// no `Object.groupBy` or `Map.groupBy` (added in Hermes 260318099).
const hermes = [
  ...["arrayBuffer", "stream"].map((property) => ({ property })),
  { object: "Object", property: "groupBy" },
  { object: "Map", property: "groupBy" },
].map((option) => ({
  ...option,
  message: "Code the Expo host reaches calls an API React Native or its Hermes lacks.",
}));

// Code the Expo host never reaches: the browser, Node, Bun, the bundler and the deployment.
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
    jsPlugins: ["./scripts/lint/shape.ts"],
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
          "packages/embedded/bench/native/**",
        ],
        rules: {
          "no-restricted-properties": ["error", ...copies],
        },
      },
      {
        // Turso is a subject of the Linear bench, and Yjs, Loro, Automerge and Diamond Types are
        // engines of the merge trace race (`bench/merge`): no shipped module, demo or worker
        // imports them, so they never reach a bundle or the package's dependencies.
        files: ["packages/embedded/src/**", "demos/**"],
        rules: {
          "no-restricted-imports": [
            "error",
            {
              patterns: [
                {
                  regex:
                    "^(@tursodatabase/|yjs($|/)|loro-crdt($|/)|@automerge/|diamond-types-web($|/))",
                  message:
                    "Shipped code imports a store or merge engine a bench races; only the bench may.",
                },
              ],
            },
          ],
        },
      },
      {
        files: ["packages/*/src/**"],
        rules: {
          "shape/no-namespace-object": "error",
        },
      },
      {
        // The engine's coverage probes write what V8's job order and error shapes are measured
        // on: awaits of plain values, promises left floating, thenables and bare expressions.
        files: ["crates/script/probes/**"],
        rules: {
          "eslint/no-unused-expressions": "off",
          "typescript/await-thenable": "off",
          "typescript/no-base-to-string": "off",
          "typescript/no-floating-promises": "off",
          "typescript/require-array-sort-compare": "off",
          "typescript/restrict-template-expressions": "off",
          "unicorn/no-single-promise-in-promise-methods": "off",
          "unicorn/no-thenable": "off",
          "unicorn/no-unnecessary-await": "off",
        },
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
      // The Rust Shape rules oxlint cannot reach (`sgconfig.yml`), and the docs' links and samples.
      shape: {
        command:
          "ast-grep test --skip-snapshot-tests && ast-grep scan && node scripts/citations.ts",
      },
      // The definition of done (AGENTS.md, "Checks"): each part caches apart.
      checks: {
        command: [
          "vp check",
          "vp run shape",
          "vp run dead",
          "node scripts/generate.ts --check",
          "cargo fmt --check",
          "cargo clippy --workspace --all-targets --locked -- -D warnings",
          "cargo clippy --workspace --all-targets --locked --all-features -- -D warnings",
        ],
      },
      // Unused files, exports and types, layer boundaries, and the production graph.
      dead: {
        command:
          "fallow dead-code --unused-files --unused-exports --unused-types --boundary-violations --fail-on-issues && fallow dead-code --unused-files --unused-exports --production --fail-on-issues && fallow dead-code --unused-exports --include-entry-exports --production --type-aware --file demos/notes/convex/embedded.generated.ts --fail-on-issues",
        cache: false,
      },
    },
  },
  staged: {
    "*": "vp check --fix",
  },
});
