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
