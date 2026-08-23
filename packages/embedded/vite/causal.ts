import { crdtWasm } from "./wasm.js";

export const causalProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/causal.ts"],
    name: "causal",
    testTimeout: 1_800_000,
  },
};
