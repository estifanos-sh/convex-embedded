import { shuffledSequence } from "./sequence.js";
import { crdtWasm } from "./wasm.js";

export const runtimeProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/runtime/**/*.ts"],
    name: "runtime",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
    testTimeout: 15_000,
  },
};
