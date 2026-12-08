import { fileURLToPath } from "node:url";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import { defineConfig } from "vite-plus";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./aliases.js";
import { linearCommands } from "./linear/commands.js";
import { signingKey } from "./benchkey.js";
import schema from "./linear/convex/schema.js";

const convexDir = fileURLToPath(new URL("./linear/convex", import.meta.url));
const localDir = fileURLToPath(new URL("./linear/local", import.meta.url));

/** The S1 slot gate (`run.ts --race slot`) in each browser, in a dedicated worker. */
const slots = (["chromium", "webkit"] as const).map(
  (browser) =>
    ({
      define: {
        __SLOT_BENCH__: JSON.stringify({ browser, out: process.env.EMBEDDED_SLOT_OUT ?? null }),
      },
      plugins: [convexEmbedded({ convexDir, local: localDir, schema, pack: { signingKey } })],
      resolve: { alias: aliases },
      optimizeDeps: { include: ["convex/browser", "convex/server"] },
      worker: { format: "es" },
      test: {
        browser: {
          commands: linearCommands,
          enabled: true,
          headless: true,
          instances: [{ browser }],
          provider: playwright({
            persistentContext: `node_modules/.cache/slot-${browser}-userdata`,
            launchOptions: browser === "chromium" ? { channel: "chromium" } : {},
          }) as never,
        },
        fileParallelism: false,
        include: ["bench/slot.ts"],
        name: `slot-${browser}`,
        testTimeout: 10 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);

export default defineConfig({ test: { projects: slots } });
