import { shuffledSequence } from "./sequence.js";
import { crdtWasm } from "./wasm.js";

export const unitProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/unit/**/*.ts"],
    name: "unit",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
  },
};
