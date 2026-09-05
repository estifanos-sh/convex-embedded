import { defineConfig } from "vite-plus";

import { crdtWasm } from "./wasm.js";

export const benchProject = {
  plugins: [crdtWasm()],
  test: {
    benchmark: {
      include: ["tests/bench/runtime.bench.ts"],
      includeSamples: false,
    },
    environment: "node",
    /** Benchmarks own the machine for their duration so a slow scenario cannot skew a parallel one. */
    fileParallelism: false,
    include: ["tests/bench/runtime.ts", "tests/bench/scale.ts", "tests/bench/crossing.ts"],
    name: "bench",
  },
};

/**
 * The node benchmark lane loads this file directly instead of `vite/tests.ts`, which pulls in the
 * browser and metal projects and with them the Playwright provider. Measuring native storage should
 * not require a headless-browser toolchain to be installed.
 */
// fallow-ignore-next-line unused-export -- Vitest loads this default export through `--config`.
export default defineConfig({ test: { projects: [benchProject] } });
