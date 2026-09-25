import { fileURLToPath } from "node:url";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../src/bundler/vite.js";
import { linearCommands } from "../bench/linear/commands.js";
import schema from "../bench/linear/convex/schema.js";
import { browserAliases, localEntryPath } from "./paths.js";

const numbers = (value: string | undefined, fallback: readonly number[]): readonly number[] =>
  value === undefined || value === "" ? fallback : value.split(",").map(Number);

/** The Linear-shaped storage bench in each browser Playwright drives; `tool bench linear` runs it. */
export const linearProjects = (["chromium", "webkit", "firefox"] as const).map(
  (browser) =>
    ({
      define: {
        __LINEAR_BENCH__: JSON.stringify({
          browser,
          scales: numbers(process.env.EMBEDDED_LINEAR_SCALES, [10_000, 100_000]),
          operations: Number(process.env.EMBEDDED_LINEAR_OPERATIONS ?? 200),
          batch: Number(process.env.EMBEDDED_LINEAR_BATCH ?? 500),
          subjects: (
            process.env.EMBEDDED_LINEAR_SUBJECTS ?? "embedded,indexeddb,opfs-floor,lsm-engine"
          ).split(","),
          out: process.env.EMBEDDED_LINEAR_OUT ?? null,
          trace: process.env.EMBEDDED_LINEAR_TRACE ?? null,
          workloads: process.env.EMBEDDED_LINEAR_WORKLOADS?.split(",") ?? null,
        }),
      },
      plugins: [
        convexEmbedded({
          convexDir: fileURLToPath(new URL("../bench/linear/convex", import.meta.url)),
          local: fileURLToPath(new URL("../bench/linear/local", import.meta.url)),
          schema,
        }),
      ],
      resolve: {
        alias: [
          ...browserAliases,
          { find: "@estifanos-sh/convex-embedded/local", replacement: localEntryPath },
        ],
      },
      optimizeDeps: { include: ["convex/browser"] },
      test: {
        browser: {
          commands: linearCommands,
          enabled: true,
          headless: true,
          instances: [{ browser }],
          // A persistent profile, as a user's browser has: an incognito context keeps OPFS and
          // IndexedDB in memory, which is not the storage being compared.
          provider: playwright({
            persistentContext: `node_modules/.cache/linear-${browser}-userdata`,
          }) as never,
        },
        fileParallelism: false,
        include: ["tests/bench/idb.ts"],
        name: `linear-${browser}`,
        testTimeout: 6 * 60 * 60 * 1000,
      },
    }) satisfies TestProjectInlineConfiguration,
);
