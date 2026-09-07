import { defineConfig } from "vite-plus";

import pack from "./tsdown.config.js";

export default defineConfig({ pack, test: { include: ["tests/*.test.ts"] } });
