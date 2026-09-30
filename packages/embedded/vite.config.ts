import { defineConfig } from "vite-plus";

import tsdownConfig from "./tsdown.config.js";

export default defineConfig({
  pack: tsdownConfig,
  run: {
    tasks: {
      "build:ts": { command: "vp pack", cache: { input: [{ auto: true }, "!dist/**"] } },
    },
  },
});
