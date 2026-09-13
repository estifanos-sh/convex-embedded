import { hostedRemoteUrl } from "./environment.js";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../src/bundler/vite.js";
import { browserRuntimeLog } from "../browser/harness/log.js";
import schema from "../fixture/hosted/schema.js";
import { replicationCommands } from "../replication/harness/commands.js";
import { browserAliases, hostedConvexDir } from "./paths.js";

export const replicationProject = {
  test: {
    browser: {
      commands: replicationCommands,
      enabled: true,
      headless: true,
      instances: [{ browser: "chromium" }],
      provider: playwright() as never,
    },
    include: ["tests/replication/browser.ts"],
    name: "replication",
    testTimeout: 120_000,
  },
  define: {
    __CONVEX_EMBEDDED_HOSTED_URL__: JSON.stringify(hostedRemoteUrl() ?? null),
  },
  plugins: [convexEmbedded({ convexDir: hostedConvexDir, schema }), browserRuntimeLog()],
  resolve: {
    alias: [...browserAliases],
  },
} satisfies TestProjectInlineConfiguration;
