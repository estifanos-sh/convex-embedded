import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import { defineConfig } from "vite-plus";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../src/bundler/vite.js";
import { aliases } from "./node.config.js";
import { signingKey } from "./benchkey.js";
import schema from "./linear/convex/schema.js";

const convexDir = fileURLToPath(new URL("./linear/convex", import.meta.url));
const localDir = fileURLToPath(new URL("./linear/local", import.meta.url));

/** The S1 slot gate (`run.ts --race gates --rows host --host browser`) in each browser, in a dedicated worker. */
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
          commands: {
            /** Writes a report anywhere the tool names, which the browser's own file command refuses. */
            slotReportWrite: async (
              _context: unknown,
              path: string,
              text: string,
            ): Promise<void> => {
              await mkdir(dirname(path), { recursive: true });
              await writeFile(path, text);
            },
          },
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
