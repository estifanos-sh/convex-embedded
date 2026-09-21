import { defineConfig } from "vite-plus";

import { defaultProjects } from "./packages/embedded/tests/config/projects.js";

const ignorePatterns = [".agents/**", ".claude/**", "**/convex/_generated/**", "vendor/**"];

export default defineConfig({
  fmt: {
    ignorePatterns,
  },
  lint: {
    ignorePatterns,
    jsPlugins: ["./config/lint.ts"],
    options: { typeAware: true, typeCheck: true },
    rules: {
      "embedded/root-terminal": "error",
    },
    overrides: [
      {
        files: ["packages/embedded/src/**"],
        rules: {
          "no-restricted-globals": ["error", "setInterval", "setTimeout"],
          "no-restricted-properties": [
            "error",
            { object: "Date", property: "now" },
            { object: "performance", property: "timeOrigin" },
          ],
        },
      },
      {
        files: [
          "packages/embedded/src/browser/lifecycle.ts",
          "packages/embedded/src/browser/coordinator/leader.ts",
          "packages/embedded/src/browser/coordinator/runtime.ts",
          "packages/embedded/src/browser/opfs.ts",
          "packages/embedded/src/browser/proxy.ts",
          "packages/embedded/src/browser/recovery.ts",
          "packages/embedded/src/browser/remote.ts",
          "packages/embedded/src/browser/runtime.ts",
          "packages/embedded/src/browser/transport.ts",
          "packages/embedded/src/devtools/core/source.ts",
          "packages/embedded/src/devtools/sink.ts",
          "packages/embedded/src/lib/time.ts",
          "packages/embedded/src/runtime/client.ts",
          "packages/embedded/src/runtime/replicate.ts",
          "packages/embedded/src/runtime/scheduler.ts",
        ],
        rules: {
          "no-restricted-globals": "off",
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
  staged: {
    "*": "vp check --fix",
  },
  test: {
    fileParallelism: false,
    projects: defaultProjects,
    root: "packages/embedded",
  },
});
