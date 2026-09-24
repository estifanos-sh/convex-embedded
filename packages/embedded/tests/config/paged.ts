import { fileURLToPath } from "node:url";
import { playwright } from "vite-plus/test/browser/providers/playwright";
import type { TestProjectInlineConfiguration } from "vitest/config";

import { convexEmbedded } from "../../src/bundler/vite.js";
import schema from "../browser/paged/convex/schema.js";
import { browserAliases } from "./paths.js";

export const pagedProjects = (["chromium", "webkit"] as const).map(
  (browser) =>
    ({
      plugins: [
        convexEmbedded({
          convexDir: fileURLToPath(new URL("../browser/paged/convex", import.meta.url)),
          schema,
        }),
      ],
      resolve: { alias: [...browserAliases] },
      optimizeDeps: { include: ["convex/browser"] },
      test: {
        browser: {
          enabled: true,
          headless: true,
          instances: [{ browser }],
          provider: playwright(
            browser === "webkit"
              ? { persistentContext: "node_modules/.cache/paged-webkit-userdata" }
              : {},
          ) as never,
        },
        fileParallelism: false,
        include: ["tests/browser/paged.ts"],
        name: `paged-${browser}`,
        testTimeout: 180_000,
      },
    }) satisfies TestProjectInlineConfiguration,
);
