import { defineConfig } from "vite-plus";

const ignorePatterns = [
  ".agents/**",
  ".claude/**",
  "**/convex/_generated/**",
  "packages/embedded/src/component/_generated/**",
];

export default defineConfig({
  fmt: {
    ignorePatterns,
  },
  lint: {
    ignorePatterns,
    options: { typeAware: true, typeCheck: true },
    overrides: [
      {
        files: ["packages/embedded/src/**"],
        rules: {
          "no-restricted-properties": [
            "error",
            { object: "Date", property: "now" },
            { object: "performance", property: "timeOrigin" },
          ],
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
        files: [
          "packages/embedded/src/component/time.ts",
          "packages/embedded/src/lib/entropy.ts",
          "packages/embedded/src/lib/time.ts",
        ],
        rules: {
          "no-restricted-properties": "off",
        },
      },
    ],
  },
  run: {
    tasks: {
      // The Shape rules `vp check` cannot express (`sgconfig.yml`), and the docs' links and samples.
      shape: {
        command:
          "ast-grep test --skip-snapshot-tests && ast-grep scan && node scripts/citations.ts",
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
