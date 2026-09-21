import { hostedRemoteUrl } from "./environment.js";
import solid from "vite-plugin-solid";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../src/bundler/vite.js";
import { browserCommands } from "../browser/harness/commands.js";
import { browserRuntimeLog } from "../browser/harness/log.js";
import schema from "../fixture/convex/schema.js";
import { browserAliases, browserConvexDir, browserLocalDir, localEntryPath } from "./paths.js";

export const browserProject = {
  define: {
    __CONVEX_EMBEDDED_HOSTED_URL__: JSON.stringify(hostedRemoteUrl() ?? null),
  },
  plugins: [
    solid(),
    convexEmbedded({
      convexDir: browserConvexDir,
      local: browserLocalDir,
      schema,
    }),
    browserRuntimeLog(),
  ],
  optimizeDeps: {
    include: [
      "@codemirror/lang-json",
      "@codemirror/lint",
      "@tanstack/devtools",
      "codemirror",
      "convex/browser",
      "solid-js",
      "solid-js/web",
    ],
  },
  resolve: {
    dedupe: ["solid-js"],
    alias: [
      ...browserAliases,
      { find: "@estifanos-sh/convex-embedded/local", replacement: localEntryPath },
    ],
  },
  test: {
    browser: {
      commands: browserCommands,
      enabled: true,
      headless: true,
      instances: [{ browser: "chromium" }],
      provider: playwright() as never,
    },
    fileParallelism: false,
    include: [
      "tests/browser/artifact.ts",
      "tests/browser/coordination.ts",
      "tests/browser/devtools-performance.tsx",
      "tests/browser/memory.ts",
      "tests/browser/field-author.ts",
      "tests/browser/protocol.ts",
      "tests/browser/runtime.ts",
      "tests/browser/stress.ts",
    ],
    name: "browser",
    testTimeout: 30_000,
  },
} satisfies TestProjectInlineConfiguration;
