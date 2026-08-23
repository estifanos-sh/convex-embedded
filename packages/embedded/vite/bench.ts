import { crdtWasm } from "./wasm.js";

export const benchProject = {
  plugins: [crdtWasm()],
  test: {
    environment: "node",
    include: ["tests/bench/runtime.ts", "tests/bench/scale.ts"],
    name: "bench",
  },
};
