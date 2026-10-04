import { hostedRemoteUrl } from "./environment.js";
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
      // The memory gates collect before they sample: a closed store's napi wrappers keep their
      // few bytes of Rust state until the JS collector finalizes them.
      provider: playwright({ launchOptions: { args: ["--js-flags=--expose-gc"] } }) as never,
    },
    fileParallelism: false,
    include: [
      "tests/browser/artifact.ts",
      "tests/browser/handles.ts",
      "tests/browser/offline.ts",
      "tests/browser/coordination.ts",
      "tests/browser/devtools.ts",
      "tests/browser/durability.ts",
      "tests/browser/memory.ts",
      "tests/browser/field-author.ts",
      "tests/browser/protocol.ts",
      "tests/browser/reset.ts",
      "tests/browser/runtime.ts",
      "tests/browser/stress.ts",
      "tests/browser/trap.ts",
    ],
    name: "browser",
    testTimeout: 30_000,
  },
} satisfies TestProjectInlineConfiguration;
