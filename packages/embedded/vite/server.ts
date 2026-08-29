import { shuffledSequence } from "./sequence.js";
import { crdtWasm } from "./wasm.js";

export const serverProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/server/**/*.ts"],
    name: "server",
    sequence: shuffledSequence,
    setupFiles: ["tests/testkit/matchers.ts"],
  },
};
