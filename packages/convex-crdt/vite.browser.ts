import { fileURLToPath } from "node:url";

import { defineConfig } from "vite-plus";
import { playwright } from "vite-plus/test/browser/providers/playwright";

export default defineConfig({
  resolve: {
    alias: [
      {
        find: "@estifanos-sh/convex-crdt",
        replacement: fileURLToPath(new URL("./dist/index.mjs", import.meta.url)),
      },
      {
        find: "@convex-crdt-test/bodycodec",
        replacement: fileURLToPath(new URL("./dist/test/bodycodec.mjs", import.meta.url)),
      },
      {
        find: "@convex-crdt-test/bundle",
        replacement: fileURLToPath(new URL("./dist/test/bundle.mjs", import.meta.url)),
      },
      {
        find: "@convex-crdt-test/conformance",
        replacement: fileURLToPath(new URL("./dist/test/conformance.mjs", import.meta.url)),
      },
      {
        find: "@convex-crdt-test/identity",
        replacement: fileURLToPath(new URL("./dist/test/identity.mjs", import.meta.url)),
      },
    ],
  },
  test: {
    browser: {
      enabled: true,
      headless: true,
      instances: [{ browser: "chromium" }],
      provider: playwright() as never,
    },
    include: ["tests/browser/**/*.test.ts"],
    name: "browser",
  },
});
