import { hostedRemoteUrl } from "./environment.js";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../src/bundler/vite.js";
import { browserAliases, browserConvexDir } from "./paths.js";
import { browserCommands } from "../browser/harness/commands.js";
import { browserRuntimeLog } from "../browser/harness/log.js";
import schema from "../fixture/convex/schema.js";

export const webkitProject = {
  define: {
    __CONVEX_EMBEDDED_HOSTED_URL__: JSON.stringify(hostedRemoteUrl() ?? null),
  },
  optimizeDeps: {
    include: ["@tanstack/devtools", "convex/browser", "convex/server"],
  },
  plugins: [convexEmbedded({ convexDir: browserConvexDir, schema }), browserRuntimeLog()],
  resolve: {
    dedupe: ["solid-js"],
    alias: [...browserAliases],
  },
  test: {
    browser: {
      commands: browserCommands,
      enabled: true,
      headless: true,
      instances: [{ browser: "webkit" }],
      provider: playwright({
        persistentContext: "node_modules/.cache/webkit-userdata",
      }) as never,
    },
    fileParallelism: false,
    include: [
      "tests/browser/artifact.ts",
      "tests/browser/handles.ts",
      "tests/browser/offline.ts",
      "tests/browser/field-author.ts",
      "tests/browser/protocol.ts",
      "tests/browser/reset.ts",
      "tests/browser/webkit.ts",
    ],
    name: "webkit",
    testTimeout: 70_000,
  },
} satisfies TestProjectInlineConfiguration;
