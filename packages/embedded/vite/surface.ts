import { shuffledSequence } from "./sequence.js";
import { crdtWasm } from "./wasm.js";

export const surfaceProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/surface/**/*.ts"],
    name: "surface",
    sequence: shuffledSequence,
  },
};
