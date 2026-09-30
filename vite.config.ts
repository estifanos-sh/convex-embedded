import { defineConfig } from "vite-plus";

import { defaultProjects } from "./packages/embedded/tests/config/projects.js";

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
      // The Shape rules `vp check` cannot express: `sgconfig.yml` lists them.
      shape: {
        command: "ast-grep test --skip-snapshot-tests && ast-grep scan",
        cache: {
          input: [
            "sgconfig.yml",
            ".ast-grep/**",
            "packages/*/src/**/*.ts",
            "packages/*/tests/**/*.ts",
            "demos/**/tests/**/*.ts",
            "tools/src/**/*.py",
            "tools/tests/**/*.py",
            "crates/*/src/**/*.rs",
            "crates/*/tests/**/*.rs",
          ],
        },
      },
    },
  },
  staged: {
    "*": "vp check --fix",
  },
  test: {
    fileParallelism: false,
    projects: defaultProjects,
    root: "packages/embedded",
  },
});
