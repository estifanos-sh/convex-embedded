import { crdtWasm } from "./wasm.js";

export const compactionProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/compaction.ts"],
    name: "compaction",
    testTimeout: 3_600_000,
  },
};
