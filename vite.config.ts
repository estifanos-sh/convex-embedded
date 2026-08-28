import { defineConfig } from "vite-plus";

import { runtimeProject } from "./packages/embedded/vite/runtime.js";
import { serverProject } from "./packages/embedded/vite/server.js";
import { storageProject } from "./packages/embedded/vite/storage.js";
import { surfaceProject } from "./packages/embedded/vite/surface.js";
import { unitProject } from "./packages/embedded/vite/unit.js";

export default defineConfig({
  fmt: {
    ignorePatterns: [".agents/**", ".claude/**", "**/convex/_generated/**", "vendor/**"],
  },
  lint: {
    ignorePatterns: [".agents/**", ".claude/**", "**/convex/_generated/**", "vendor/**"],
    options: { typeAware: true, typeCheck: true },
  },
  staged: {
    "*": "vp check --fix",
  },
  test: {
    fileParallelism: false,
    projects: [unitProject, storageProject, runtimeProject, serverProject, surfaceProject],
    root: "packages/embedded",
  },
});
