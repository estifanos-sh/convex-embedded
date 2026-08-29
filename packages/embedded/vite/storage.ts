import { shuffledSequence } from "./sequence.js";
import { crdtWasm } from "./wasm.js";

export const storageProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/storage/**/*.ts"],
    name: "storage",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
};
