import { defineConfig } from "vite-plus";

export const benchProject = {
  test: {
    benchmark: {
      include: ["tests/bench/runtime.bench.ts"],
      includeSamples: false,
    },
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/runtime.ts", "tests/bench/scale.ts", "tests/bench/crossing.ts"],
    name: "bench",
  },
};

// Node benchmarks must load without the browser projects and Playwright provider.
export default defineConfig({ test: { projects: [benchProject] } });
