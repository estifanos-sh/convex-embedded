import { defineConfig } from "vite-plus";

import { defaultProjects } from "./packages/embedded/tests/config/projects.js";

const ignorePatterns = [
  ".agents/**",
  ".claude/**",
  "**/convex/_generated/**",
  "packages/embedded/src/component/_generated/**",
  "vendor/**",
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
      // Each `&&` step caches on the files it reads, so an unchanged component skips contract
      // generation, codegen, and the package build. `dist/` is this task's output, never its input.
      "bindings:generate": {
        command:
          "node packages/embedded/scripts/contract.ts && convex codegen --component-dir packages/embedded/src/component --typecheck disable && vp run @estifanos-sh/convex-embedded#build:ts",
        input: [{ auto: true }, "!packages/embedded/dist/**"],
      },
      // The Shape rules `vp check` cannot express: `sgconfig.yml` lists them.
      shape: {
        command: "ast-grep scan",
        input: ["sgconfig.yml", ".ast-grep/**", "packages/*/src/**/*.ts"],
      },
      // `convex dev` resolves the component through `dist/` and only rebundles when its config
      // changes, so the touch runs on every invocation, cache hit or not.
      bindings: {
        command: "touch convex/convex.config.ts",
        cache: false,
        dependsOn: ["bindings:generate"],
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
